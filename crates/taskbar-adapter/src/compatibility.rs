//! Revalidate built-in evidence against the file AND the already loaded image.
//! Does not load modules or invoke any private entry point.
use litetray_adapter_protocol::{
    HostLayout,
    compatibility::{self, Module, Resolved, Role},
};
use sha2::{Digest, Sha256};
use std::{io::Read, path::PathBuf};
use windows_sys::Win32::System::{LibraryLoader::*, SystemInformation::GetWindowsDirectoryW};

fn system_root() -> Result<PathBuf, String> {
    let mut path = vec![0u16; 32768];
    let length = unsafe { GetWindowsDirectoryW(path.as_mut_ptr(), path.len() as u32) } as usize;
    if length == 0 || length >= path.len() {
        return Err("无法取得 Windows 目录".into());
    }
    Ok(PathBuf::from(String::from_utf16_lossy(&path[..length])))
}
fn read(path: &std::path::Path) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    if file.metadata().map_err(|e| e.to_string())?.len() > 128 * 1024 * 1024 {
        return Err("系统模块超过检查上限".into());
    }
    file.take(128 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > 128 * 1024 * 1024 {
        return Err("系统模块超过检查上限".into());
    }
    Ok(bytes)
}
/// Reconstruct the implementation locally. The host supplies no trusted
/// offsets/profile override: both processes recognize their own system files.
pub(crate) fn recognize_system(tray: bool) -> Result<Resolved, String> {
    let root = system_root()?;
    let recognize =
        |role, path: &str| compatibility::recognize(role, path, &read(&root.join(path))?);
    let taskbar = recognize(Role::Taskbar, "System32/taskbar.dll")?;
    let shell = recognize(Role::Shell, "System32/twinui.pcshell.dll")?;
    let mut candidates = Vec::new();
    if tray {
        for path in [
            "SystemApps/MicrosoftWindows.Client.Core_cw5n1h2txyewy/SystemTray.dll",
            "SystemApps/MicrosoftWindows.Client.Core_cw5n1h2txyewy/Taskbar.View.dll",
        ] {
            if let Ok(found) = recognize(Role::Tray, path) {
                candidates.push(found);
            }
        }
        if candidates.len() != 1 {
            return Err("无法独立识别唯一的托盘模块实现，未启用托盘复制".into());
        }
    }
    compatibility::assemble(&taskbar, &shell, candidates.first())
}
pub(crate) fn resolve(layout: &HostLayout, tray: bool) -> Result<Resolved, String> {
    let plan = recognize_system(tray)?;
    if layout != &plan.host {
        return Err("宿主布局与当前任务栏模块实现不一致".into());
    }
    Ok(plan)
}
pub(crate) fn resolve_adaptive(
    layout: &HostLayout,
    tray: bool,
    reference: Option<&litetray_adapter_protocol::adaptive::Reference>,
) -> Result<Resolved, String> {
    let Some(reference) = reference else {
        return resolve(layout, tray);
    };
    use litetray_adapter_protocol::{adaptive::MAX_REPORT, pe};
    reference.validate()?;
    let file = std::fs::File::open(&reference.path).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    file.take(MAX_REPORT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    let evidence = reference.decode(&bytes)?;
    let plan = evidence.resolve(tray)?;
    if layout != &plan.host {
        return Err("自动适配宿主布局与请求不一致".into());
    }
    let profile = evidence.profile()?;
    let root = system_root()?;
    for role in Role::ALL {
        if role == Role::Tray && !tray {
            continue;
        }
        let Some(module) = role.module(profile) else {
            continue;
        };
        let disk = read(&root.join(&module.relative_path))?;
        evidence.verify_image(role, &disk)?;
        let base =
            unsafe { loaded_at(module, &root.join(module.relative_path.replace('/', "\\")))? };
        let preferred = pe::preferred_image_base(&disk)?;
        for check in evidence.checks.iter().filter(|c| c.role == role) {
            let address = base
                .checked_add(check.rva as usize)
                .ok_or("自动适配地址溢出")?;
            let section = pe::rva_bytes(&disk, check.rva, check.bytes.len())?.1;
            unsafe {
                crate::inspect::check_region(
                    address,
                    check.bytes.len(),
                    base,
                    section.characteristics & 0x20000000 != 0,
                )?;
            }
            let mut expected = check.bytes.clone();
            for offset in &check.relocations {
                let offset = *offset as usize;
                let value = u64::from_le_bytes(
                    expected[offset..offset + 8]
                        .try_into()
                        .map_err(|_| "重定位范围无效")?,
                );
                let relocated = value.wrapping_sub(preferred).wrapping_add(base as u64);
                expected[offset..offset + 8].copy_from_slice(&relocated.to_le_bytes());
            }
            let actual = unsafe { crate::read_memory(address, expected.len()) }
                .ok_or("自动适配分析区域不可读")?;
            if actual != expected && !validate_cfg_override(&disk, base, check.rva, &actual)? {
                return Err(format!(
                    "{} 的自动适配分析区域在内存中已变化（0x{:x}）",
                    module.name, check.rva
                ));
            }
        }
    }
    crate::events::record("adaptive verified", &plan.id);
    Ok(plan)
}

fn validate_cfg_override(
    disk: &[u8],
    base: usize,
    rva: u32,
    actual: &[u8],
) -> Result<bool, String> {
    use litetray_adapter_protocol::{ModuleIdentity, adaptive::dispatch_override, pe};
    use windows_sys::Win32::System::Memory::*;
    if actual.len() != 5 || actual[0] != 0xe9 {
        return Ok(false);
    }
    let Some(slot) = dispatch_override(disk, rva)? else {
        return Ok(false);
    };
    let displacement = i32::from_le_bytes(actual[1..5].try_into().unwrap());
    let destination = base
        .checked_add(rva as usize + 5)
        .and_then(|value| value.checked_add_signed(displacement as isize))
        .ok_or("CFG 加载目标溢出")?;
    let root = system_root()?;
    let bytes = read(&root.join("System32/ntdll.dll"))?;
    let image = pe::identity(&bytes)?;
    let module = Module {
        name: "ntdll.dll".into(),
        relative_path: "System32/ntdll.dll".into(),
        sha256: image.sha256,
        identity: ModuleIdentity {
            machine: image.machine,
            timestamp: image.timestamp,
            image_size: image.image_size,
            pdb_guid: image.pdb_guid,
            pdb_age: image.pdb_age,
        },
    };
    unsafe {
        let ntdll = loaded_at(&module, &root.join(module.relative_path.replace('/', "\\")))?;
        crate::inspect::check_region(base + slot as usize, 8, base, false)?;
        let dispatch = crate::inspect::pointer(base + slot as usize)?;
        // Windows can map its CFG dispatch page immediately past ntdll's
        // on-disk SizeOfImage. Both destinations must belong to that verified
        // system image allocation and executable, non-writable image memory.
        for pointer in [dispatch, destination] {
            let mut info: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
            if VirtualQuery(pointer as *const _, &mut info, std::mem::size_of_val(&info)) == 0
                || info.AllocationBase as usize != ntdll
                || info.Type != MEM_IMAGE
                || info.State != MEM_COMMIT
                || info.Protect != PAGE_EXECUTE_READ
            {
                return Err("CFG 动态目标未绑定到系统加载器的只读执行映像".into());
            }
        }
    }
    Ok(true)
}
pub(crate) fn verified_file(expected: &Module) -> Result<PathBuf, String> {
    let path = system_root()?.join(expected.relative_path.replace('/', "\\"));
    let bytes = read(&path)?;
    if format!("{:x}", Sha256::digest(&bytes)) != expected.sha256 {
        return Err(format!(
            "{} 与本次识别的模块不一致，拒绝私有接口调用",
            expected.name
        ));
    }
    Ok(path)
}
pub(crate) unsafe fn loaded(expected: &Module) -> Result<usize, String> {
    unsafe { loaded_at(expected, &verified_file(expected)?) }
}

// The caller has already checked the exact file bytes for this path.
unsafe fn loaded_at(expected: &Module, expected_path: &std::path::Path) -> Result<usize, String> {
    unsafe {
        let module = GetModuleHandleW(crate::wide(&expected.name).as_ptr());
        if module.is_null() {
            return Err(format!("{} 尚未加载", expected.name));
        }
        let mut path = vec![0u16; 32768];
        let length = GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) as usize;
        if length == 0
            || length >= path.len()
            || !String::from_utf16_lossy(&path[..length])
                .eq_ignore_ascii_case(&expected_path.to_string_lossy())
        {
            return Err(format!("{} 的已加载路径不匹配", expected.name));
        }
        let identity = crate::loaded_identity(module as usize).ok_or("无法识别已加载系统模块")?;
        if !expected.matches_loaded(&identity) {
            return Err(format!("{} 的内存模块身份不匹配", expected.name));
        }
        Ok(module as usize)
    }
}
