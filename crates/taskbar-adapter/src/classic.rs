//! Windows 10 classic taskbar clock width reservation inside Explorer.
//! Hooks Explorer's `ClockButton::CalculateMinimumSize` (used by both primary
//! `TrayClockWClass` via `CTrayNotify` and secondary `ClockButton` via
//! `CSecondaryTray`) so Explorer itself allocates horizontal room for wider
//! clock templates and shrinks/shifts adjacent controls cleanly.
//!
//! Safety invariants:
//! - The target function is located structurally from `explorer.exe`'s own
//!   `.text` and `.pdata` sections without hardcoded build RVAs; if the match
//!   is missing or ambiguous, preparation fails cleanly without installing a
//!   hook.
//! - The DLL is pinned before the process-lifetime MinHook trampoline is
//!   created; when stopped or when the host exits/times out, the detour is a
//!   zero-side-effect pass-through and Explorer immediately relayouts back to
//!   its native clock width.
mod mirror;
use litetray_adapter_protocol::{
    VERSION,
    classic::{
        Action, CLASSIC_COMMAND_TAG, CLASSIC_PREPARE_TAG, CLASSIC_RECEIVER_CLASS,
        CLASSIC_REPLY_TAG, Command, MAX_CLOCK_WIDTH, MIN_CLOCK_WIDTH, Prepare, Reply, Width,
    },
    clock::{LEASE_MILLIS, Owner},
};
use minhook::MH_STATUS;
use std::{
    cell::RefCell,
    collections::HashMap,
    ffi::c_void,
    ptr::{null, null_mut},
    rc::Rc,
    sync::{
        OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::InvalidateRect,
    System::{
        DataExchange::COPYDATASTRUCT, LibraryLoader::*, SystemInformation::GetTickCount64,
        Threading::*,
    },
    UI::WindowsAndMessaging::*,
};

const WATCHDOG_CLASS: &str = "LiteTray.ClassicWatchdog.v1";
const WATCHDOG_TIMER: usize = 1;
const WATCHDOG_INTERVAL: u32 = 1000;
const CLOCK_BUTTON_HWND_OFFSET: usize = 0x08;

type CalculateMinimumSizeFn = unsafe extern "system" fn(*const c_void, *mut SIZE, u64) -> *mut SIZE;

static ORIGINAL_CALC_MIN_SIZE: AtomicUsize = AtomicUsize::new(0);
static HOOK_READY: OnceLock<Result<(), String>> = OnceLock::new();

unsafe extern "system" {
    fn MH_Initialize() -> MH_STATUS;
    fn MH_CreateHook(
        target: *mut c_void,
        detour: *mut c_void,
        original: *mut *mut c_void,
    ) -> MH_STATUS;
    fn MH_EnableHook(target: *mut c_void) -> MH_STATUS;
}

struct AttachedClock {
    taskbar: HWND,
    parent: HWND,
    clock: HWND,
    width: u32,
    mirror: Option<Rc<mirror::Tray>>,
}

struct Session {
    owner: Owner,
    process: HANDLE,
    endpoint: HWND,
    class: Vec<u16>,
    last_sequence: u64,
    last_heartbeat: u64,
    clocks: HashMap<usize, AttachedClock>,
    stopped: bool,
}

thread_local! {
    static ACTIVE: RefCell<Option<Rc<RefCell<Session>>>> = const { RefCell::new(None) };
}

fn horizontal_taskbar(taskbar: HWND) -> bool {
    let mut rect = RECT::default();
    if unsafe { GetWindowRect(taskbar, &mut rect) } == 0 {
        return false;
    }
    (rect.right - rect.left) >= (rect.bottom - rect.top)
}

fn adjusted_width(native_cx: i32, desired_width: u32, horizontal: bool) -> i32 {
    if !horizontal || desired_width == 0 || native_cx <= 0 {
        return native_cx;
    }
    let clamped = desired_width.clamp(MIN_CLOCK_WIDTH, MAX_CLOCK_WIDTH) as i32;
    native_cx.max(clamped)
}

fn trigger_relayout(targets: &[(HWND, HWND)]) {
    let intl = crate::wide("intl");
    let mut visited_parents = Vec::new();
    let mut visited_bars = Vec::new();
    for &(parent, taskbar) in targets {
        unsafe {
            if !parent.is_null() && IsWindow(parent) != 0 && !visited_parents.contains(&parent) {
                visited_parents.push(parent);
                // Sending WM_SETTINGCHANGE("intl") to TrayNotifyWnd (primary)
                // or Shell_SecondaryTrayWnd (secondary) runs ClockButton::OnSettingChange,
                // which clears the cached size and invokes OnMinimumSizeChanged on the
                // taskbar host so adjacent controls and task lists resize cleanly.
                SendMessageTimeoutW(
                    parent,
                    WM_SETTINGCHANGE,
                    0,
                    intl.as_ptr() as isize,
                    SMTO_ABORTIFHUNG,
                    250,
                    null_mut(),
                );
            }
            if !taskbar.is_null() && IsWindow(taskbar) != 0 && !visited_bars.contains(&taskbar) {
                visited_bars.push(taskbar);
                InvalidateRect(taskbar, null(), 1);
            }
        }
    }
}

unsafe extern "system" fn detour_calculate_minimum_size(
    this: *const c_void,
    out: *mut SIZE,
    available: u64,
) -> *mut SIZE {
    let original_addr = ORIGINAL_CALC_MIN_SIZE.load(Ordering::Acquire);
    if original_addr == 0 {
        return out;
    }
    let original: CalculateMinimumSizeFn = unsafe { std::mem::transmute(original_addr) };
    let result = unsafe { original(this, out, available) };
    if result.is_null() || this.is_null() {
        return result;
    }
    unsafe {
        let size = &mut *result;
        if size.cx <= 0 || size.cy <= 0 {
            return result;
        }
        let hwnd = *(this.byte_add(CLOCK_BUTTON_HWND_OFFSET).cast::<HWND>());
        let override_info = ACTIVE.with(|cell| {
            let active = cell.borrow();
            let session = active.as_ref()?.try_borrow().ok()?;
            if session.stopped {
                return None;
            }
            let entry = session.clocks.get(&(hwnd as usize))?;
            Some((entry.width, entry.taskbar, entry.mirror.clone()))
        });
        if let Some((desired, taskbar, tray)) = override_info {
            let horizontal = horizontal_taskbar(taskbar);
            size.cx = adjusted_width(size.cx, desired, horizontal);
            if horizontal && let Some(tray) = tray {
                size.cx = tray.reserve(size.cx);
            }
        }
    }
    result
}

fn read_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    let slice = bytes.get(offset..offset + 2)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[derive(Clone, Copy)]
struct RuntimeFunction {
    begin: u32,
    end: u32,
    unwind: u32,
}

fn lookup_runtime_function(pdata: &[RuntimeFunction], rva: u32) -> Option<RuntimeFunction> {
    let idx = pdata.partition_point(|entry| entry.end <= rva);
    let entry = *pdata.get(idx)?;
    (entry.begin <= rva && rva < entry.end).then_some(entry)
}

fn resolve_function_entry(image: &[u8], pdata: &[RuntimeFunction], rva: u32) -> Option<u32> {
    let mut current = lookup_runtime_function(pdata, rva)?;
    // Follow UNW_FLAG_CHAININFO (bit 5 of UNWIND_INFO byte 0) for shrink-wrapped
    // functions whose prologue lives in a parent RUNTIME_FUNCTION entry.
    for _ in 0..8 {
        let unwind_off = current.unwind as usize;
        let version_flags = *image.get(unwind_off)?;
        let flags = version_flags >> 3;
        if (flags & 0x04) == 0 {
            return Some(current.begin);
        }
        let code_count = *image.get(unwind_off + 2)? as usize;
        let aligned_codes = (code_count + 1) & !1;
        let chain_off = unwind_off.checked_add(4)?.checked_add(aligned_codes * 2)?;
        let begin = read_u32(image, chain_off)?;
        let end = read_u32(image, chain_off + 4)?;
        let unwind = read_u32(image, chain_off + 8)?;
        if begin == current.begin && end == current.end {
            return Some(current.begin);
        }
        current = RuntimeFunction { begin, end, unwind };
    }
    Some(current.begin)
}

/// Locates `ClockButton::CalculateMinimumSize` inside a virtual-address-mapped
/// PE64 image (such as the loaded `explorer.exe` module) using structural
/// prologue/field patterns verified against `.pdata` `RUNTIME_FUNCTION` bounds.
fn find_calculate_minimum_size_rva(image: &[u8]) -> Result<u32, String> {
    if read_u16(image, 0) != Some(0x5a4d) {
        return Err("无效的宿主可执行文件头".into());
    }
    let lfanew = read_u32(image, 0x3c).ok_or("缺少 PE 头偏移")? as usize;
    if read_u32(image, lfanew) != Some(0x0000_4550) {
        return Err("无效的 PE 签名".into());
    }
    if read_u16(image, lfanew + 4) != Some(0x8664) {
        return Err("仅支持 64 位经典任务栏布局挂接".into());
    }
    let section_count = read_u16(image, lfanew + 6).ok_or("缺少节数量")? as usize;
    let opt_size = read_u16(image, lfanew + 20).ok_or("缺少可选头大小")? as usize;
    let opt_off = lfanew + 24;
    if read_u16(image, opt_off) != Some(0x020b) {
        return Err("宿主镜像不是 PE32+".into());
    }
    let dir_count = read_u32(image, opt_off + 108).unwrap_or(0);
    if dir_count <= 3 {
        return Err("宿主镜像缺少异常目录".into());
    }
    let exc_rva = read_u32(image, opt_off + 112 + 3 * 8).ok_or("缺少异常表 RVA")? as usize;
    let exc_size = read_u32(image, opt_off + 112 + 3 * 8 + 4).ok_or("缺少异常表大小")? as usize;
    let exc_end = exc_rva.checked_add(exc_size).ok_or("异常表范围溢出")?;
    let exc_bytes = image.get(exc_rva..exc_end).ok_or("异常表超出镜像范围")?;

    let mut pdata = Vec::with_capacity(exc_size / 12);
    for chunk in exc_bytes.as_chunks::<12>().0 {
        let begin = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        let end = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
        let unwind = u32::from_le_bytes([chunk[8], chunk[9], chunk[10], chunk[11]]);
        if begin == 0 && end == 0 {
            break;
        }
        pdata.push(RuntimeFunction { begin, end, unwind });
    }
    if pdata.is_empty() {
        return Err("宿主异常表为空".into());
    }

    let sec_off = opt_off + opt_size;
    let mut text_range: Option<(usize, usize)> = None;
    for i in 0..section_count {
        let o = sec_off + i * 40;
        let name = image.get(o..o + 8).ok_or("节表超出镜像范围")?;
        if name == b".text\0\0\0" {
            let vsize = read_u32(image, o + 8).ok_or("缺少 .text 大小")? as usize;
            let vaddr = read_u32(image, o + 12).ok_or("缺少 .text 地址")? as usize;
            let end = vaddr.saturating_add(vsize).min(image.len());
            if vaddr < end {
                text_range = Some((vaddr, end));
            }
            break;
        }
    }
    let (text_va, text_end) = text_range.ok_or("未找到宿主 .text 代码节")?;
    let text = &image[text_va..text_end];

    // Structural fingerprint shared by Win10 21H2 and 22H2 ClockButton::CalculateMinimumSize:
    // - Prologue loads HWND from [this + 0x08] (`48 8b 49 08`), passes GWL_STYLE (-16:
    //   `8d 50 f0` or `ba f0 ff ff ff`) to GetWindowLongW, and tests WS_VISIBLE (`0f ba e0 1c`).
    // - Following body checks cached DPI `[rdi + 0xd8]`, cache-valid `[rdi + 0xb8]`,
    //   and cached time size `[rdi + 0xbc]`.
    const BT_WS_VISIBLE: &[u8] = &[0x0f, 0xba, 0xe0, 0x1c];
    const LOAD_HWND: &[u8] = &[0x48, 0x8b, 0x49, 0x08];
    const GWL_STYLE_LEA: &[u8] = &[0x8d, 0x50, 0xf0];
    const GWL_STYLE_MOV: &[u8] = &[0xba, 0xf0, 0xff, 0xff, 0xff];
    const OFF_DPI: &[u8] = &[0xd8, 0x00, 0x00, 0x00];
    const OFF_VALID: &[u8] = &[0xb8, 0x00, 0x00, 0x00];
    const OFF_TIME: &[u8] = &[0xbc, 0x00, 0x00, 0x00];

    let mut matches = Vec::new();
    let mut cursor = 0usize;
    while cursor + BT_WS_VISIBLE.len() <= text.len() {
        let Some(rel) = text[cursor..]
            .windows(BT_WS_VISIBLE.len())
            .position(|w| w == BT_WS_VISIBLE)
        else {
            break;
        };
        let pos = cursor + rel;
        cursor = pos + 1;

        let before = &text[pos.saturating_sub(32)..pos];
        if !contains_bytes(before, LOAD_HWND)
            || (!contains_bytes(before, GWL_STYLE_LEA) && !contains_bytes(before, GWL_STYLE_MOV))
        {
            continue;
        }
        let after = &text[pos..(pos + 260).min(text.len())];
        if !contains_bytes(after, OFF_DPI)
            || !contains_bytes(after, OFF_VALID)
            || !contains_bytes(after, OFF_TIME)
        {
            continue;
        }
        let hit_rva = (text_va + pos) as u32;
        if let Some(entry) = resolve_function_entry(image, &pdata, hit_rva)
            && hit_rva.saturating_sub(entry) < 0x80
            && !matches.contains(&entry)
        {
            matches.push(entry);
        }
    }

    match matches.as_slice() {
        [only] => Ok(*only),
        [] => Err("未能在当前 Explorer 中定位经典任务栏时钟布局入口".into()),
        _ => Err("当前 Explorer 中的经典任务栏时钟布局入口不唯一，已跳过挂接".into()),
    }
}

unsafe fn locate_explorer_calc_min_size() -> Result<usize, String> {
    unsafe {
        let base = GetModuleHandleW(null());
        if base.is_null() {
            return Err("无法获取 Explorer 主模块基址".into());
        }
        let base_ptr = base.cast::<u8>();
        let header_slice = std::slice::from_raw_parts(base_ptr, 0x1000);
        if read_u16(header_slice, 0) != Some(0x5a4d) {
            return Err("Explorer 主模块头无效".into());
        }
        let lfanew = read_u32(header_slice, 0x3c).ok_or("缺少 Explorer PE 偏移")? as usize;
        if lfanew + 0x100 > header_slice.len() {
            return Err("Explorer PE 头超出首页范围".into());
        }
        let size_of_image =
            read_u32(header_slice, lfanew + 24 + 56).ok_or("缺少 Explorer 镜像大小")? as usize;
        if !(0x2000..=64 * 1024 * 1024).contains(&size_of_image) {
            return Err("Explorer 镜像大小异常".into());
        }
        let image = std::slice::from_raw_parts(base_ptr, size_of_image);
        let rva = find_calculate_minimum_size_rva(image)?;
        Ok(base as usize + rva as usize)
    }
}

unsafe fn ensure_hook_installed() -> Result<(), String> {
    HOOK_READY
        .get_or_init(|| unsafe {
            let target = locate_explorer_calc_min_size()?;
            let status = MH_Initialize();
            if status != MH_STATUS::MH_OK && status != MH_STATUS::MH_ERROR_ALREADY_INITIALIZED {
                return Err(format!("初始化经典时钟宽度钩子失败：{status:?}"));
            }
            let mut original = null_mut();
            let status = MH_CreateHook(
                target as *mut c_void,
                detour_calculate_minimum_size as *mut c_void,
                &mut original,
            );
            if status != MH_STATUS::MH_OK {
                return Err(format!("准备经典时钟宽度钩子失败：{status:?}"));
            }
            ORIGINAL_CALC_MIN_SIZE.store(original as usize, Ordering::Release);
            let status = MH_EnableHook(target as *mut c_void);
            if status != MH_STATUS::MH_OK {
                ORIGINAL_CALC_MIN_SIZE.store(0, Ordering::Release);
                return Err(format!("启用经典时钟宽度钩子失败：{status:?}"));
            }
            Ok(())
        })
        .clone()
}

impl Session {
    fn alive(&self, now: u64) -> bool {
        if self.stopped {
            return false;
        }
        if now.saturating_sub(self.last_heartbeat) > LEASE_MILLIS {
            return false;
        }
        unsafe {
            if WaitForSingleObject(self.process, 0) != WAIT_TIMEOUT {
                return false;
            }
            let receiver = self.owner.receiver as HWND;
            let mut pid = 0;
            GetWindowThreadProcessId(receiver, &mut pid) != 0 && pid == self.owner.process_id
        }
    }

    fn has_live_clocks(&self) -> bool {
        self.clocks
            .values()
            .any(|entry| unsafe { IsWindow(entry.clock) != 0 })
    }

    fn apply_widths(&mut self, widths: &[Width]) -> Vec<(HWND, HWND)> {
        let mut dirty = Vec::new();
        for item in widths {
            if let Some(entry) = self.clocks.get_mut(&(item.clock as usize))
                && entry.width != item.width
            {
                entry.width = item.width;
                dirty.push((entry.parent, entry.taskbar));
            }
        }
        dirty
    }

    fn teardown(&mut self) -> Vec<(HWND, HWND)> {
        if self.stopped {
            return Vec::new();
        }
        self.stopped = true;
        let dirty: Vec<(HWND, HWND)> = self
            .clocks
            .drain()
            .map(|(_, entry)| (entry.parent, entry.taskbar))
            .collect();
        if !self.endpoint.is_null() {
            let hwnd = self.endpoint;
            self.endpoint = null_mut();
            unsafe {
                KillTimer(hwnd, WATCHDOG_TIMER);
                DestroyWindow(hwnd);
            }
        }
        if !self.class.is_empty() {
            unsafe {
                UnregisterClassW(self.class.as_ptr(), GetModuleHandleW(null()));
            }
            self.class.clear();
        }
        if !self.process.is_null() {
            unsafe {
                CloseHandle(self.process);
            }
            self.process = null_mut();
        }
        dirty
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.teardown();
    }
}

unsafe extern "system" fn watchdog_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_TIMER if w == WATCHDOG_TIMER => {
                let expired = ACTIVE.with(|cell| {
                    let active = cell.borrow();
                    let Some(session) = active.as_ref() else {
                        return false;
                    };
                    let Ok(session) = session.try_borrow() else {
                        return false;
                    };
                    !session.alive(GetTickCount64()) || !session.has_live_clocks()
                });
                if expired {
                    stop_active();
                } else {
                    let mirrors = ACTIVE.with(|cell| {
                        let active = cell.borrow();
                        let session = active.as_ref()?.try_borrow().ok()?;
                        Some(
                            session
                                .clocks
                                .values()
                                .filter_map(|entry| entry.mirror.clone())
                                .collect::<Vec<_>>(),
                        )
                    });
                    for tray in mirrors.unwrap_or_default() {
                        tray.refresh();
                    }
                }
                0
            }
            WM_COPYDATA if l != 0 => {
                let copy = &*(l as *const COPYDATASTRUCT);
                if copy.dwData != CLASSIC_COMMAND_TAG
                    || copy.cbData == 0
                    || copy.cbData as usize > litetray_adapter_protocol::MAX_REQUEST
                    || copy.lpData.is_null()
                {
                    return 0;
                }
                let sender = w as HWND;
                let mut pid = 0;
                GetWindowThreadProcessId(sender, &mut pid);
                if pid == 0
                    || crate::class_name(sender) != CLASSIC_RECEIVER_CLASS
                    || !crate::same_installation(pid)
                {
                    return 0;
                }
                let bytes =
                    std::slice::from_raw_parts(copy.lpData.cast::<u8>(), copy.cbData as usize);
                let Ok(command) = Command::decode(bytes) else {
                    return 0;
                };
                if command.owner.process_id != pid || command.owner.receiver != sender as u64 {
                    return 0;
                }
                let mut stop_now = false;
                let mut dirty = Vec::new();
                let accepted = ACTIVE.with(|cell| {
                    let active = cell.borrow();
                    let Some(session_rc) = active.as_ref() else {
                        return false;
                    };
                    let Ok(mut session) = session_rc.try_borrow_mut() else {
                        return false;
                    };
                    if session.stopped
                        || session.owner != command.owner
                        || command.sequence <= session.last_sequence
                    {
                        return false;
                    }
                    session.last_sequence = command.sequence;
                    session.last_heartbeat = GetTickCount64();
                    match &command.action {
                        Action::SetWidths { widths } => dirty = session.apply_widths(widths),
                        Action::Heartbeat => {}
                        Action::Stop => stop_now = true,
                    }
                    true
                });
                if stop_now {
                    stop_active();
                } else if !dirty.is_empty() {
                    // Relayout runs AFTER releasing the ACTIVE/Session borrow because
                    // Explorer synchronously invokes ClockButton::CalculateMinimumSize
                    // on this thread during WM_SETTINGCHANGE.
                    trigger_relayout(&dirty);
                }
                LRESULT::from(accepted)
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

fn stop_active() {
    let previous = ACTIVE.with(|cell| cell.borrow_mut().take());
    let dirty = if let Some(session) = previous {
        if let Ok(mut guard) = session.try_borrow_mut() {
            guard.teardown()
        } else {
            Vec::new()
        }
    } else {
        Vec::new()
    };
    if !dirty.is_empty() {
        trigger_relayout(&dirty);
    }
}

fn validate_target(bar: HWND, clock: HWND, secondary: bool) -> Option<HWND> {
    unsafe {
        if bar.is_null() || clock.is_null() || IsWindow(bar) == 0 || IsWindow(clock) == 0 {
            return None;
        }
        let mut bar_pid = 0;
        let bar_tid = GetWindowThreadProcessId(bar, &mut bar_pid);
        let mut clock_pid = 0;
        let clock_tid = GetWindowThreadProcessId(clock, &mut clock_pid);
        let self_pid = GetCurrentProcessId();
        let self_tid = GetCurrentThreadId();
        if bar_pid != self_pid
            || bar_tid != self_tid
            || clock_pid != self_pid
            || clock_tid != self_tid
        {
            return None;
        }
        if GetAncestor(clock, GA_ROOT) != bar {
            return None;
        }
        let expected_bar = if secondary {
            "Shell_SecondaryTrayWnd"
        } else {
            "Shell_TrayWnd"
        };
        let expected_clock = if secondary {
            "ClockButton"
        } else {
            "TrayClockWClass"
        };
        if crate::class_name(bar) != expected_bar || crate::class_name(clock) != expected_clock {
            return None;
        }
        let parent = GetParent(clock);
        if parent.is_null() || IsWindow(parent) == 0 {
            return None;
        }
        let expected_parent = if secondary {
            "Shell_SecondaryTrayWnd"
        } else {
            "TrayNotifyWnd"
        };
        (crate::class_name(parent) == expected_parent).then_some(parent)
    }
}

unsafe fn prepare(request: &Prepare) -> Result<Reply, String> {
    unsafe {
        stop_active();

        let mut module = null_mut();
        if GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
            crate::LiteTrayCallWndProc as *const u16,
            &mut module,
        ) == 0
        {
            return Err("无法保持经典任务栏适配模块生命周期".into());
        }

        ensure_hook_installed()?;

        let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, request.owner.process_id);
        if process.is_null() {
            return Err("无法监视经典任务栏宿主进程".into());
        }

        let class = crate::wide(&format!(
            "{WATCHDOG_CLASS}.{}.{:x}",
            GetCurrentThreadId(),
            watchdog_proc as *const () as usize
        ));
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(watchdog_proc),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            CloseHandle(process);
            return Err("无法注册经典任务栏监视窗口".into());
        }
        let endpoint = CreateWindowExW(
            0,
            class.as_ptr(),
            class.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            null_mut(),
            instance,
            null(),
        );
        if endpoint.is_null() {
            UnregisterClassW(class.as_ptr(), instance);
            CloseHandle(process);
            return Err("无法创建经典任务栏监视窗口".into());
        }
        if SetTimer(endpoint, WATCHDOG_TIMER, WATCHDOG_INTERVAL, None) == 0 {
            DestroyWindow(endpoint);
            UnregisterClassW(class.as_ptr(), instance);
            CloseHandle(process);
            return Err("无法启动经典任务栏监视定时器".into());
        }

        let mut clocks = HashMap::new();
        let mut attached = Vec::new();
        let mut dirty = Vec::new();
        let mut failure = None;
        for target in &request.targets {
            let bar = target.taskbar as HWND;
            let clock = target.clock as HWND;
            let Some(parent) = validate_target(bar, clock, target.secondary) else {
                continue;
            };
            clocks.insert(
                clock as usize,
                AttachedClock {
                    taskbar: bar,
                    parent,
                    clock,
                    width: target.width,
                    mirror: if target.mirror {
                        match mirror::Tray::create(bar, clock, module) {
                            Ok(tray) => Some(tray),
                            Err(error) => {
                                failure = Some(error);
                                break;
                            }
                        }
                    } else {
                        None
                    },
                },
            );
            attached.push(target.clock);
            dirty.push((parent, bar));
        }
        if attached.len() != request.targets.len() {
            KillTimer(endpoint, WATCHDOG_TIMER);
            DestroyWindow(endpoint);
            UnregisterClassW(class.as_ptr(), instance);
            CloseHandle(process);
            return Err(failure.unwrap_or_else(|| "部分经典任务栏窗口已经失效".into()));
        }

        let session = Rc::new(RefCell::new(Session {
            owner: request.owner.clone(),
            process,
            endpoint,
            class,
            last_sequence: 0,
            last_heartbeat: GetTickCount64(),
            clocks,
            stopped: false,
        }));
        ACTIVE.with(|cell| *cell.borrow_mut() = Some(session));
        trigger_relayout(&dirty);
        Ok(Reply {
            version: VERSION,
            owner: request.owner.clone(),
            endpoint: endpoint as u64,
            attached,
            error: None,
        })
    }
}

pub(crate) unsafe fn request(taskbar: HWND, sender: HWND, data: isize) {
    unsafe {
        let copy = &*(data as *const COPYDATASTRUCT);
        if copy.dwData != CLASSIC_PREPARE_TAG
            || copy.cbData == 0
            || copy.cbData as usize > litetray_adapter_protocol::MAX_REQUEST
            || copy.lpData.is_null()
        {
            return;
        }
        let bytes =
            std::slice::from_raw_parts(copy.lpData.cast::<u8>(), copy.cbData as usize).to_vec();
        let Ok(request) = Prepare::decode(&bytes) else {
            return;
        };
        let mut pid = 0;
        GetWindowThreadProcessId(sender, &mut pid);
        if sender as u64 != request.owner.receiver
            || pid != request.owner.process_id
            || crate::class_name(sender) != CLASSIC_RECEIVER_CLASS
            || !crate::same_installation(pid)
            || !request.targets.iter().any(|t| t.taskbar == taskbar as u64)
        {
            return;
        }
        let reply = crate::events::install_fault_beacon()
            .and_then(|()| prepare(&request))
            .unwrap_or_else(|error| Reply {
                version: VERSION,
                owner: request.owner.clone(),
                endpoint: 0,
                attached: Vec::new(),
                error: Some(error.chars().take(1000).collect()),
            });
        let Ok(bytes) = serde_json::to_vec(&reply) else {
            return;
        };
        let copy = COPYDATASTRUCT {
            dwData: CLASSIC_REPLY_TAG,
            cbData: bytes.len() as u32,
            lpData: bytes.as_ptr() as *mut _,
        };
        let mut accepted = 0;
        let sent = SendMessageTimeoutW(
            sender,
            WM_COPYDATA,
            taskbar as usize,
            &copy as *const _ as isize,
            SMTO_ABORTIFHUNG,
            1000,
            &mut accepted,
        );
        if (sent == 0 || accepted != 1) && reply.error.is_none() {
            stop_active();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_pe64(text_body: &[u8], fn_start_offset: u32, chained: bool) -> Vec<u8> {
        let mut img = vec![0u8; 0x4000];
        // DOS header
        img[0..2].copy_from_slice(&0x5a4du16.to_le_bytes());
        img[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        // PE signature + COFF header (x64, 1 section, opt size 0xf0)
        img[0x80..0x84].copy_from_slice(&0x0000_4550u32.to_le_bytes());
        img[0x84..0x86].copy_from_slice(&0x8664u16.to_le_bytes());
        img[0x86..0x88].copy_from_slice(&1u16.to_le_bytes());
        img[0x94..0x96].copy_from_slice(&0x00f0u16.to_le_bytes());
        // Optional header PE32+
        let opt = 0x98;
        img[opt..opt + 2].copy_from_slice(&0x020bu16.to_le_bytes());
        let image_len = img.len() as u32;
        img[opt + 56..opt + 60].copy_from_slice(&image_len.to_le_bytes());
        img[opt + 108..opt + 112].copy_from_slice(&16u32.to_le_bytes());
        // Exception directory at 0x2000, size 24 bytes
        img[opt + 112 + 24..opt + 112 + 28].copy_from_slice(&0x2000u32.to_le_bytes());
        img[opt + 112 + 28..opt + 112 + 32].copy_from_slice(&24u32.to_le_bytes());
        // .text section header at opt + 0xf0 = 0x188
        let sec = opt + 0xf0;
        img[sec..sec + 8].copy_from_slice(b".text\0\0\0");
        img[sec + 8..sec + 12].copy_from_slice(&0x1000u32.to_le_bytes());
        img[sec + 12..sec + 16].copy_from_slice(&0x1000u32.to_le_bytes());
        // Copy .text bytes at RVA 0x1000
        img[0x1000..0x1000 + text_body.len()].copy_from_slice(text_body);

        // .pdata at RVA 0x2000, unwind info at RVA 0x3000
        let fn_begin = 0x1000 + fn_start_offset;
        if chained {
            // Primary entry: fn_begin..fn_begin+0x20, unwind at 0x3000 (no chain)
            img[0x2000..0x2004].copy_from_slice(&fn_begin.to_le_bytes());
            img[0x2004..0x2008].copy_from_slice(&(fn_begin + 0x20).to_le_bytes());
            img[0x2008..0x200c].copy_from_slice(&0x3000u32.to_le_bytes());
            img[0x3000] = 0x01; // version 1, flags 0
            // Chained entry covering hit at fn_begin+0x20..fn_begin+0x180, unwind at 0x3020
            img[0x200c..0x2010].copy_from_slice(&(fn_begin + 0x20).to_le_bytes());
            img[0x2010..0x2014].copy_from_slice(&(fn_begin + 0x180).to_le_bytes());
            img[0x2014..0x2018].copy_from_slice(&0x3020u32.to_le_bytes());
            img[0x3020] = (0x04 << 3) | 0x01; // UNW_FLAG_CHAININFO
            img[0x3022] = 0; // 0 unwind codes
            img[0x3024..0x3028].copy_from_slice(&fn_begin.to_le_bytes());
            img[0x3028..0x302c].copy_from_slice(&(fn_begin + 0x20).to_le_bytes());
            img[0x302c..0x3030].copy_from_slice(&0x3000u32.to_le_bytes());
        } else {
            img[0x2000..0x2004].copy_from_slice(&fn_begin.to_le_bytes());
            img[0x2004..0x2008].copy_from_slice(&(fn_begin + 0x180).to_le_bytes());
            img[0x2008..0x200c].copy_from_slice(&0x3000u32.to_le_bytes());
            img[0x3000] = 0x01;
        }
        img
    }

    #[test]
    fn adjusted_width_expands_only_horizontal_and_preserves_native_floor() {
        assert_eq!(adjusted_width(73, 0, true), 73);
        assert_eq!(adjusted_width(73, 180, true), 180);
        // Never shrinks below Explorer's own minimum text width.
        assert_eq!(adjusted_width(73, 50, true), 73);
        // Vertical taskbars keep native geometry untouched.
        assert_eq!(adjusted_width(73, 180, false), 73);
        // Hidden clock (0 width) stays hidden.
        assert_eq!(adjusted_width(0, 180, true), 0);
        // Out-of-range widths clamp cleanly.
        assert_eq!(adjusted_width(73, 9999, true), MAX_CLOCK_WIDTH as i32);
    }

    #[test]
    fn finder_locates_calculate_minimum_size_and_follows_chained_unwind() {
        let mut body = vec![0x90u8; 0x200];
        // Prologue + WS_VISIBLE check at offset 0x40 (within fn starting at 0x10)
        body[0x30..0x34].copy_from_slice(&[0x48, 0x8b, 0x49, 0x08]); // mov rcx, [rcx+8]
        body[0x34..0x37].copy_from_slice(&[0x8d, 0x50, 0xf0]); // lea edx, [rax-16]
        body[0x40..0x44].copy_from_slice(&[0x0f, 0xba, 0xe0, 0x1c]); // bt eax, 0x1c
        body[0x80..0x84].copy_from_slice(&[0xd8, 0x00, 0x00, 0x00]); // [rdi+0xd8]
        body[0x90..0x94].copy_from_slice(&[0xb8, 0x00, 0x00, 0x00]); // [rdi+0xb8]
        body[0xa0..0xa4].copy_from_slice(&[0xbc, 0x00, 0x00, 0x00]); // [rdi+0xbc]

        let plain = synthetic_pe64(&body, 0x10, false);
        assert_eq!(find_calculate_minimum_size_rva(&plain).unwrap(), 0x1010);

        let chained = synthetic_pe64(&body, 0x10, true);
        assert_eq!(find_calculate_minimum_size_rva(&chained).unwrap(), 0x1010);

        // Missing pattern returns a clean error instead of guessing.
        let empty = synthetic_pe64(&[0x90u8; 0x200], 0x10, false);
        assert!(find_calculate_minimum_size_rva(&empty).is_err());
    }
}
