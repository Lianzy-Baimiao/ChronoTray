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
    cell::{Cell, RefCell},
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
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

const WATCHDOG_CLASS: &str = "LiteTray.ClassicWatchdog.v1";
const WATCHDOG_TIMER: usize = 1;
const WATCHDOG_INTERVAL: u32 = 1000;
const CLOCK_BUTTON_HWND_OFFSET: usize = 0x08;
const MAX_EXPLORER_IMAGE: usize = 64 * 1024 * 1024;
const MAX_SECTION_READ: usize = 32 * 1024 * 1024;
const TASKBAR_RESERVE_PERCENT: i32 = 70;
/// StartAllBack (and classic Win7/8 `CTrayClock`) queries the clock's minimum
/// size by sending `WM_USER + 100` (`0x0464`) to `TrayClockWClass` and packing
/// `(cx, cy)` into the low/high 16-bit words of the `LRESULT`.
const WM_CLOCK_CALC_MIN_SIZE: u32 = WM_USER + 100;
const CLOCK_SUBCLASS_ID: usize = 0x4c54_434c; // "LTCL"

type CalculateMinimumSizeFn = unsafe extern "system" fn(*const c_void, *mut SIZE, u64) -> *mut SIZE;

const EXPORTED_CALC_MIN_SIZE: &[u8] = b"?CalculateMinimumSize@ClockButton@@QEAA?AUtagSIZE@@U2@@Z\0";

static ORIGINAL_CALC_MIN_SIZE: AtomicUsize = AtomicUsize::new(0);
static HOOK_READY: OnceLock<Result<usize, String>> = OnceLock::new();

#[derive(Clone, Copy, PartialEq, Eq)]
enum HookKind {
    /// Native Windows 10 / ExplorerPatcher: MinHook on `ClockButton::CalculateMinimumSize`.
    MinHook,
    /// StartAllBack: Win32 window subclass on `TrayClockWClass` (`WM_USER + 100`).
    MessageSubclass,
}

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
    secondary: bool,
    width: u32,
    mirror: Option<Rc<mirror::Tray>>,
    subclassed: bool,
}

struct Session {
    owner: Owner,
    process: HANDLE,
    endpoint: HWND,
    class: Vec<u16>,
    hook_kind: HookKind,
    last_sequence: u64,
    last_heartbeat: u64,
    clocks: HashMap<usize, AttachedClock>,
    pending_relayout: Vec<(HWND, HWND, HookKind)>,
    stopped: bool,
}

thread_local! {
    static ACTIVE: RefCell<Option<Rc<RefCell<Session>>>> = const { RefCell::new(None) };
    static PREPARING: Cell<bool> = const { Cell::new(false) };
}

struct PreparingGuard;
impl PreparingGuard {
    fn try_enter() -> Option<Self> {
        PREPARING
            .try_with(|flag| {
                if flag.get() {
                    None
                } else {
                    flag.set(true);
                    Some(Self)
                }
            })
            .ok()
            .flatten()
    }
}
impl Drop for PreparingGuard {
    fn drop(&mut self) {
        let _ = PREPARING.try_with(|flag| flag.set(false));
    }
}

fn taskbar_width_if_horizontal(taskbar: HWND) -> Option<i32> {
    let mut rect = RECT::default();
    if unsafe { GetWindowRect(taskbar, &mut rect) } == 0 {
        return None;
    }
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    (width >= height && width > 0).then_some(width)
}

fn horizontal_taskbar(taskbar: HWND) -> bool {
    taskbar_width_if_horizontal(taskbar).is_some()
}

fn adjusted_width(native_cx: i32, desired_width: u32, horizontal: bool) -> i32 {
    if !horizontal || desired_width == 0 || native_cx <= 0 {
        return native_cx;
    }
    let clamped = desired_width.clamp(MIN_CLOCK_WIDTH, MAX_CLOCK_WIDTH) as i32;
    native_cx.max(clamped)
}

fn cap_reserved_total(native_cx: i32, total_cx: i32, taskbar_width: i32) -> i32 {
    if taskbar_width <= 0 {
        return total_cx;
    }
    let cap = (i64::from(taskbar_width) * i64::from(TASKBAR_RESERVE_PERCENT) / 100) as i32;
    total_cx.min(cap.max(native_cx))
}

fn unpack_packed_size(value: LRESULT) -> (i32, i32) {
    let raw = value as usize;
    ((raw & 0xffff) as i32, ((raw >> 16) & 0xffff) as i32)
}

fn pack_packed_size(cx: i32, cy: i32) -> LRESULT {
    let w = cx.clamp(0, u16::MAX as i32) as usize;
    let h = cy.clamp(0, u16::MAX as i32) as usize;
    ((h << 16) | w) as LRESULT
}

fn trigger_relayout(targets: &[(HWND, HWND)]) -> Vec<(HWND, HWND)> {
    let with_kind: Vec<(HWND, HWND, HookKind)> = targets
        .iter()
        .map(|&(parent, taskbar)| (parent, taskbar, HookKind::MinHook))
        .collect();
    trigger_relayout_with(&with_kind)
        .into_iter()
        .map(|(parent, taskbar, _)| (parent, taskbar))
        .collect()
}

fn trigger_relayout_with(targets: &[(HWND, HWND, HookKind)]) -> Vec<(HWND, HWND, HookKind)> {
    let intl = crate::wide("intl");
    let mut visited_parents = Vec::new();
    let mut visited_bars = Vec::new();
    let mut timed_out = Vec::new();
    for &(parent, taskbar, kind) in targets {
        unsafe {
            if !parent.is_null() && IsWindow(parent) != 0 && !visited_parents.contains(&parent) {
                visited_parents.push(parent);
                let sent = match kind {
                    HookKind::MinHook => {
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
                        )
                    }
                    HookKind::MessageSubclass => {
                        // StartAllBack's TrayNotifyWnd handles WM_USER (0x0400) by
                        // querying each tray child's size (via WM_USER+100 on
                        // TrayClockWClass) and atomically resizing ReBarWindow32/WorkerW
                        // and TrayNotifyWnd on both primary and secondary taskbars.
                        SendMessageTimeoutW(
                            parent,
                            WM_USER,
                            0,
                            0,
                            SMTO_ABORTIFHUNG,
                            250,
                            null_mut(),
                        )
                    }
                };
                if sent == 0 {
                    timed_out.push((parent, taskbar, kind));
                }
            }
            if !taskbar.is_null() && IsWindow(taskbar) != 0 && !visited_bars.contains(&taskbar) {
                visited_bars.push(taskbar);
                InvalidateRect(taskbar, null(), 1);
            }
        }
    }
    timed_out
}

unsafe extern "system" fn clock_size_subclass_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    unsafe {
        if msg == WM_NCDESTROY {
            RemoveWindowSubclass(hwnd, Some(clock_size_subclass_proc), CLOCK_SUBCLASS_ID);
            return DefSubclassProc(hwnd, msg, w, l);
        }
        let result = DefSubclassProc(hwnd, msg, w, l);
        if msg != WM_CLOCK_CALC_MIN_SIZE {
            return result;
        }
        let (native_cx, native_cy) = unpack_packed_size(result);
        if native_cx <= 0 || native_cy <= 0 {
            return result;
        }
        let override_info = ACTIVE
            .try_with(|cell| {
                let active = cell.try_borrow().ok()?;
                let session = active.as_ref()?.try_borrow().ok()?;
                if session.stopped || session.hook_kind != HookKind::MessageSubclass {
                    return None;
                }
                let entry = session.clocks.get(&(hwnd as usize))?;
                Some((entry.width, entry.taskbar))
            })
            .ok()
            .flatten();
        let Some((desired, taskbar)) = override_info else {
            return result;
        };
        let bar_width = taskbar_width_if_horizontal(taskbar);
        let horizontal = bar_width.is_some();
        let clock_cx = adjusted_width(native_cx, desired, horizontal);
        let final_cx = bar_width.map_or(clock_cx, |bw| cap_reserved_total(native_cx, clock_cx, bw));
        pack_packed_size(final_cx, native_cy)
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
        let native_cx = size.cx;
        let hwnd = *(this.byte_add(CLOCK_BUTTON_HWND_OFFSET).cast::<HWND>());
        let override_info = ACTIVE
            .try_with(|cell| {
                let active = cell.try_borrow().ok()?;
                let session = active.as_ref()?.try_borrow().ok()?;
                if session.stopped {
                    return None;
                }
                let entry = session.clocks.get(&(hwnd as usize))?;
                Some((entry.width, entry.taskbar, entry.mirror.clone()))
            })
            .ok()
            .flatten();
        if let Some((desired, taskbar, tray)) = override_info {
            let bar_width = taskbar_width_if_horizontal(taskbar);
            let horizontal = bar_width.is_some();
            let clock_cx = adjusted_width(native_cx, desired, horizontal);
            let total_cx = if horizontal && let Some(tray) = tray {
                tray.reserve(clock_cx)
            } else {
                clock_cx
            };
            size.cx = bar_width.map_or(total_cx, |w| cap_reserved_total(native_cx, total_cx, w));
        }
    }
    result
}

trait ImageReader {
    fn size_of_image(&self) -> usize;
    fn read(&self, rva: usize, len: usize) -> Option<Vec<u8>>;
}

struct ProcessImage {
    base: usize,
    size_of_image: usize,
}

impl ImageReader for ProcessImage {
    fn size_of_image(&self) -> usize {
        self.size_of_image
    }

    fn read(&self, rva: usize, len: usize) -> Option<Vec<u8>> {
        let end = rva.checked_add(len)?;
        if end > self.size_of_image {
            return None;
        }
        let addr = self.base.checked_add(rva)?;
        unsafe { crate::read_memory_bounded(addr, len, MAX_SECTION_READ) }
    }
}

#[cfg(test)]
struct SliceImage<'a>(&'a [u8]);

#[cfg(test)]
impl ImageReader for SliceImage<'_> {
    fn size_of_image(&self) -> usize {
        self.0.len()
    }

    fn read(&self, rva: usize, len: usize) -> Option<Vec<u8>> {
        Some(self.0.get(rva..rva.checked_add(len)?)?.to_vec())
    }
}

fn read_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    let slice = bytes.get(offset..offset.checked_add(2)?)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset.checked_add(4)?)?;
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

fn resolve_function_entry(
    reader: &impl ImageReader,
    pdata: &[RuntimeFunction],
    rva: u32,
    text_va: usize,
    text_end: usize,
) -> Option<u32> {
    let mut current = lookup_runtime_function(pdata, rva)?;
    // Follow both RUNTIME_FUNCTION_INDIRECT (bit 0 of UnwindInfoAddress) and
    // UNW_FLAG_CHAININFO (bit 5 of UNWIND_INFO byte 0) for shrink-wrapped or
    // PGO-split functions whose prologue lives in a primary RUNTIME_FUNCTION.
    for _ in 0..8 {
        if (current.unwind & 1) != 0 {
            let target_rva = (current.unwind & !1) as usize;
            if (target_rva & 3) != 0 {
                return None;
            }
            let bytes = reader.read(target_rva, 12)?;
            let begin = read_u32(&bytes, 0)?;
            let end = read_u32(&bytes, 4)?;
            let unwind = read_u32(&bytes, 8)?;
            if begin == current.begin && end == current.end && unwind == current.unwind {
                return None;
            }
            current = RuntimeFunction { begin, end, unwind };
            continue;
        }
        let unwind_off = current.unwind as usize;
        if (unwind_off & 3) != 0 {
            return None;
        }
        let head = reader.read(unwind_off, 4)?;
        let version_flags = head[0];
        let version = version_flags & 0x07;
        if version != 1 && version != 2 {
            return None;
        }
        let flags = version_flags >> 3;
        if (flags & 0x04) == 0 {
            let begin = current.begin as usize;
            return (text_va..text_end)
                .contains(&begin)
                .then_some(current.begin);
        }
        let code_count = head[2] as usize;
        let aligned_codes = (code_count + 1) & !1;
        let chain_off = unwind_off.checked_add(4)?.checked_add(aligned_codes * 2)?;
        let chain = reader.read(chain_off, 12)?;
        let begin = read_u32(&chain, 0)?;
        let end = read_u32(&chain, 4)?;
        let unwind = read_u32(&chain, 8)?;
        if begin == current.begin && end == current.end && unwind == current.unwind {
            return None;
        }
        current = RuntimeFunction { begin, end, unwind };
    }
    None
}

/// Locates `ClockButton::CalculateMinimumSize` inside a virtual-address-mapped
/// PE64 image (such as the loaded `explorer.exe` module) using structural
/// prologue/field patterns verified against `.pdata` `RUNTIME_FUNCTION` bounds.
fn find_calculate_minimum_size_rva_from(reader: &impl ImageReader) -> Result<u32, String> {
    let header_len = reader.size_of_image().min(0x1000);
    let header = reader
        .read(0, header_len)
        .ok_or("无法读取宿主可执行文件头")?;
    if read_u16(&header, 0) != Some(0x5a4d) {
        return Err("无效的宿主可执行文件头".into());
    }
    let lfanew = read_u32(&header, 0x3c).ok_or("缺少 PE 头偏移")? as usize;
    if read_u32(&header, lfanew) != Some(0x0000_4550) {
        return Err("无效的 PE 签名".into());
    }
    if read_u16(&header, lfanew + 4) != Some(0x8664) {
        return Err("仅支持 64 位经典任务栏布局挂接".into());
    }
    let section_count = read_u16(&header, lfanew + 6).ok_or("缺少节数量")? as usize;
    let opt_size = read_u16(&header, lfanew + 20).ok_or("缺少可选头大小")? as usize;
    let opt_off = lfanew.checked_add(24).ok_or("PE 头偏移溢出")?;
    if read_u16(&header, opt_off) != Some(0x020b) {
        return Err("宿主镜像不是 PE32+".into());
    }
    let dir_count = read_u32(&header, opt_off + 108).unwrap_or(0);
    if dir_count <= 3 {
        return Err("宿主镜像缺少异常目录".into());
    }
    let exc_rva = read_u32(&header, opt_off + 112 + 3 * 8).ok_or("缺少异常表 RVA")? as usize;
    let exc_size = read_u32(&header, opt_off + 112 + 3 * 8 + 4).ok_or("缺少异常表大小")? as usize;
    let exc_bytes = reader
        .read(exc_rva, exc_size)
        .ok_or("异常表超出镜像范围或不可读")?;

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

    let sec_off = opt_off.checked_add(opt_size).ok_or("节表偏移溢出")?;
    let sec_table_len = section_count.checked_mul(40).ok_or("节表大小溢出")?;
    let sec_table = reader
        .read(sec_off, sec_table_len)
        .ok_or("节表超出镜像范围")?;
    let mut text_range: Option<(usize, usize)> = None;
    for i in 0..section_count {
        let o = i * 40;
        let name = sec_table.get(o..o + 8).ok_or("节表超出镜像范围")?;
        if name == b".text\0\0\0" {
            let vsize = read_u32(&sec_table, o + 8).ok_or("缺少 .text 大小")? as usize;
            let vaddr = read_u32(&sec_table, o + 12).ok_or("缺少 .text 地址")? as usize;
            let end = vaddr.saturating_add(vsize).min(reader.size_of_image());
            if vaddr < end {
                text_range = Some((vaddr, end));
            }
            break;
        }
    }
    let (text_va, text_end) = text_range.ok_or("未找到宿主 .text 代码节")?;
    let text = reader
        .read(text_va, text_end - text_va)
        .ok_or("无法读取宿主 .text 代码节")?;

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

        let hit_rva = (text_va + pos) as u32;
        let Some(entry) = resolve_function_entry(reader, &pdata, hit_rva, text_va, text_end) else {
            continue;
        };
        let Some(delta) = hit_rva.checked_sub(entry) else {
            continue;
        };
        if delta >= 0x80 {
            continue;
        }
        let Some(func) = lookup_runtime_function(&pdata, hit_rva) else {
            continue;
        };
        let entry_pos = (entry as usize).saturating_sub(text_va);
        let fn_end_pos = (func.end as usize).saturating_sub(text_va).min(text.len());
        let before_start = pos.saturating_sub(32).max(entry_pos);
        let after_end = (pos + 260).min(fn_end_pos);
        if before_start >= pos || pos >= after_end {
            continue;
        }
        let before = &text[before_start..pos];
        if !contains_bytes(before, LOAD_HWND)
            || (!contains_bytes(before, GWL_STYLE_LEA) && !contains_bytes(before, GWL_STYLE_MOV))
        {
            continue;
        }
        let after = &text[pos..after_end];
        if !contains_bytes(after, OFF_DPI)
            || !contains_bytes(after, OFF_VALID)
            || !contains_bytes(after, OFF_TIME)
        {
            continue;
        }
        if !matches.contains(&entry) {
            matches.push(entry);
        }
    }

    match matches.as_slice() {
        [only] => Ok(*only),
        [] => Err("未能在当前 Explorer 中定位经典任务栏时钟布局入口".into()),
        _ => Err("当前 Explorer 中的经典任务栏时钟布局入口不唯一，已跳过挂接".into()),
    }
}

#[cfg(test)]
fn find_calculate_minimum_size_rva(image: &[u8]) -> Result<u32, String> {
    find_calculate_minimum_size_rva_from(&SliceImage(image))
}

fn verify_exported_calc_min_size(bytes: &[u8]) -> bool {
    const BT_WS_VISIBLE: &[u8] = &[0x0f, 0xba, 0xe0, 0x1c];
    const WS_VISIBLE_IMM: &[u8] = &[0x00, 0x00, 0x00, 0x10];
    const LOAD_HWND: &[u8] = &[0x48, 0x8b, 0x49, 0x08];
    const GWL_STYLE_LEA: &[u8] = &[0x8d, 0x50, 0xf0];
    const GWL_STYLE_MOV: &[u8] = &[0xba, 0xf0, 0xff, 0xff, 0xff];

    bytes.len() >= 0x40
        && contains_bytes(bytes, LOAD_HWND)
        && (contains_bytes(bytes, GWL_STYLE_MOV) || contains_bytes(bytes, GWL_STYLE_LEA))
        && (contains_bytes(bytes, BT_WS_VISIBLE) || contains_bytes(bytes, WS_VISIBLE_IMM))
}

unsafe fn clock_module_handle(clock: HWND) -> HMODULE {
    unsafe {
        let mut owner_module: HMODULE = null_mut();
        let class_proc = GetClassLongPtrW(clock, GCLP_WNDPROC) as *const u16;
        if !class_proc.is_null()
            && GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
                    | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                class_proc,
                &mut owner_module,
            ) != 0
            && !owner_module.is_null()
        {
            return owner_module;
        }
        let hinst = GetWindowLongPtrW(clock, GWLP_HINSTANCE) as HMODULE;
        if !hinst.is_null() {
            return hinst;
        }
        GetModuleHandleW(null())
    }
}

unsafe fn locate_calc_min_size(base: HMODULE) -> Result<usize, String> {
    unsafe {
        if base.is_null() {
            return Err("无法获取经典任务栏模块基址".into());
        }
        // ExplorerPatcher's ep_taskbar.*.dll exports ClockButton::CalculateMinimumSize
        // directly with standard MSVC x64 C++ member ABI (hidden SIZE* in RDX, HWND at [rcx+8]).
        if let Some(exported) = GetProcAddress(base, EXPORTED_CALC_MIN_SIZE.as_ptr()) {
            let addr = exported as usize;
            let bytes = crate::read_memory(addr, 0x80).ok_or("无法读取经典任务栏导出函数入口")?;
            if verify_exported_calc_min_size(&bytes) {
                return Ok(addr);
            }
            return Err("经典任务栏导出函数签名与预期不符，已跳过挂接".into());
        }
        let base_addr = base as usize;
        let header = crate::read_memory(base_addr, 0x1000).ok_or("无法读取经典任务栏模块头")?;
        if read_u16(&header, 0) != Some(0x5a4d) {
            return Err("经典任务栏模块头无效".into());
        }
        let lfanew = read_u32(&header, 0x3c).ok_or("缺少经典任务栏 PE 偏移")? as usize;
        if lfanew + 0x100 > header.len() {
            return Err("经典任务栏 PE 头超出首页范围".into());
        }
        let size_of_image =
            read_u32(&header, lfanew + 24 + 56).ok_or("缺少经典任务栏镜像大小")? as usize;
        if !(0x2000..=MAX_EXPLORER_IMAGE).contains(&size_of_image) {
            return Err("经典任务栏镜像大小异常".into());
        }
        let reader = ProcessImage {
            base: base_addr,
            size_of_image,
        };
        let rva = find_calculate_minimum_size_rva_from(&reader)?;
        base_addr
            .checked_add(rva as usize)
            .ok_or_else(|| "经典任务栏函数地址溢出".into())
    }
}

unsafe fn probe_calc_min_size_message(
    bar: HWND,
    parent: HWND,
    clock: HWND,
    clock_module: HMODULE,
) -> bool {
    unsafe {
        if crate::class_name(clock) != "TrayClockWClass"
            || crate::class_name(parent) != "TrayNotifyWnd"
            || clock_module_handle(parent) != clock_module
        {
            return false;
        }
        let mut rc = RECT::default();
        if GetClientRect(bar, &mut rc) == 0 {
            return false;
        }
        let mut raw = 0usize;
        let sent = SendMessageTimeoutW(
            clock,
            WM_CLOCK_CALC_MIN_SIZE,
            (rc.right - rc.left).max(0) as WPARAM,
            (rc.bottom - rc.top).max(0) as LPARAM,
            SMTO_ABORTIFHUNG,
            250,
            &mut raw,
        );
        if sent == 0 {
            return false;
        }
        let (cx, cy) = unpack_packed_size(raw as LRESULT);
        cx > 0 && cy > 0 && cx <= MAX_CLOCK_WIDTH as i32
    }
}

unsafe fn ensure_minhook_installed(base: HMODULE, target: usize) -> Result<(), String> {
    if base.is_null() {
        return Err("无法获取经典任务栏模块基址".into());
    }
    let expected_base = base as usize;
    let ready = HOOK_READY.get_or_init(|| unsafe {
        let exe = GetModuleHandleW(null());
        if base != exe {
            let mut pinned = null_mut();
            if GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
                base as *const u16,
                &mut pinned,
            ) == 0
            {
                return Err("无法保持经典任务栏宿主模块生命周期".into());
            }
        }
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
        Ok(expected_base)
    });
    match ready {
        Ok(hooked_base) if *hooked_base == expected_base => Ok(()),
        Ok(_) => Err("经典任务栏宿主模块已变化，请重启资源管理器后重试".into()),
        Err(error) => Err(error.clone()),
    }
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

    fn prune_dead_clocks(&mut self) -> (Vec<Rc<mirror::Tray>>, bool) {
        let mut removed = Vec::new();
        self.clocks.retain(|_, entry| {
            let valid = validate_target(entry.taskbar, entry.clock, entry.secondary)
                .is_some_and(|parent| parent == entry.parent);
            if !valid {
                if entry.subclassed {
                    entry.subclassed = false;
                    unsafe {
                        if IsWindow(entry.clock) != 0 {
                            RemoveWindowSubclass(
                                entry.clock,
                                Some(clock_size_subclass_proc),
                                CLOCK_SUBCLASS_ID,
                            );
                        }
                    }
                }
                if let Some(tray) = entry.mirror.take() {
                    removed.push(tray);
                }
            }
            valid
        });
        (removed, !self.clocks.is_empty())
    }

    fn apply_widths(&mut self, widths: &[Width]) -> Option<Vec<(HWND, HWND, HookKind)>> {
        if !widths
            .iter()
            .all(|item| self.clocks.contains_key(&(item.clock as usize)))
        {
            return None;
        }
        let kind = self.hook_kind;
        let mut dirty = Vec::new();
        for item in widths {
            if let Some(entry) = self.clocks.get_mut(&(item.clock as usize))
                && entry.width != item.width
            {
                entry.width = item.width;
                dirty.push((entry.parent, entry.taskbar, kind));
            }
        }
        Some(dirty)
    }

    fn teardown(&mut self) -> Vec<(HWND, HWND, HookKind)> {
        if self.stopped {
            return Vec::new();
        }
        self.stopped = true;
        self.pending_relayout.clear();
        let kind = self.hook_kind;
        let mut dirty = Vec::new();
        for (_, mut entry) in self.clocks.drain() {
            if entry.subclassed {
                entry.subclassed = false;
                unsafe {
                    if IsWindow(entry.clock) != 0 {
                        RemoveWindowSubclass(
                            entry.clock,
                            Some(clock_size_subclass_proc),
                            CLOCK_SUBCLASS_ID,
                        );
                    }
                }
            }
            if let Some(tray) = entry.mirror {
                tray.close();
            }
            dirty.push((entry.parent, entry.taskbar, kind));
        }
        if !self.endpoint.is_null() {
            let hwnd = self.endpoint;
            self.endpoint = null_mut();
            unsafe {
                if IsWindow(hwnd) != 0 {
                    KillTimer(hwnd, WATCHDOG_TIMER);
                    DestroyWindow(hwnd);
                }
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
        let dirty = self.teardown();
        if !dirty.is_empty() {
            let _ = trigger_relayout_with(&dirty);
        }
    }
}

fn queue_relayout_retry(targets: Vec<(HWND, HWND, HookKind)>) {
    if targets.is_empty() {
        return;
    }
    let _ = ACTIVE.try_with(|cell| {
        let Ok(active) = cell.try_borrow() else {
            return;
        };
        let Some(session_rc) = active.as_ref() else {
            return;
        };
        if let Ok(mut session) = session_rc.try_borrow_mut()
            && !session.stopped
        {
            for target in targets {
                if !session.pending_relayout.contains(&target) {
                    session.pending_relayout.push(target);
                }
            }
        }
    });
}

unsafe extern "system" fn watchdog_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_NCDESTROY => {
                let matched = ACTIVE
                    .try_with(|cell| {
                        let Ok(active) = cell.try_borrow() else {
                            return false;
                        };
                        let Some(session_rc) = active.as_ref() else {
                            return false;
                        };
                        let Ok(mut session) = session_rc.try_borrow_mut() else {
                            return false;
                        };
                        if session.endpoint == hwnd {
                            session.endpoint = null_mut();
                            true
                        } else {
                            false
                        }
                    })
                    .unwrap_or(false);
                if matched {
                    crate::events::record("classic watchdog destroyed", "stopping session");
                    stop_active();
                }
                DefWindowProcW(hwnd, msg, w, l)
            }
            WM_TIMER if w == WATCHDOG_TIMER => {
                enum TickAction {
                    Ignore,
                    Stop,
                    Refresh {
                        dead_mirrors: Vec<Rc<mirror::Tray>>,
                        retry_relayout: Vec<(HWND, HWND, HookKind)>,
                        mirrors: Vec<Rc<mirror::Tray>>,
                    },
                }
                let action = ACTIVE
                    .try_with(|cell| {
                        let Ok(active) = cell.try_borrow() else {
                            return TickAction::Ignore;
                        };
                        let Some(session_rc) = active.as_ref() else {
                            return TickAction::Ignore;
                        };
                        let Ok(mut session) = session_rc.try_borrow_mut() else {
                            return TickAction::Ignore;
                        };
                        if session.endpoint != hwnd {
                            return TickAction::Ignore;
                        }
                        if !session.alive(GetTickCount64()) {
                            return TickAction::Stop;
                        }
                        let (dead_mirrors, any_live) = session.prune_dead_clocks();
                        if !any_live {
                            for tray in dead_mirrors {
                                tray.close();
                            }
                            return TickAction::Stop;
                        }
                        let retry_relayout = std::mem::take(&mut session.pending_relayout);
                        let mirrors = session
                            .clocks
                            .values()
                            .filter_map(|entry| entry.mirror.clone())
                            .collect::<Vec<_>>();
                        TickAction::Refresh {
                            dead_mirrors,
                            retry_relayout,
                            mirrors,
                        }
                    })
                    .unwrap_or(TickAction::Ignore);
                match action {
                    TickAction::Ignore => {}
                    TickAction::Stop => {
                        crate::events::record(
                            "classic session stopped",
                            "lease expired or host/clocks unavailable",
                        );
                        stop_active();
                    }
                    TickAction::Refresh {
                        dead_mirrors,
                        retry_relayout,
                        mirrors,
                    } => {
                        for tray in dead_mirrors {
                            tray.close();
                        }
                        if !retry_relayout.is_empty() {
                            let _ = trigger_relayout_with(&retry_relayout);
                        }
                        for tray in mirrors {
                            tray.refresh();
                        }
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
                let now = GetTickCount64();
                let mut stop_now = false;
                let mut dirty = Vec::new();
                let accepted = ACTIVE
                    .try_with(|cell| {
                        let Ok(active) = cell.try_borrow() else {
                            return false;
                        };
                        let Some(session_rc) = active.as_ref() else {
                            return false;
                        };
                        let Ok(mut session) = session_rc.try_borrow_mut() else {
                            return false;
                        };
                        if session.endpoint != hwnd
                            || session.stopped
                            || session.owner != command.owner
                            || command.sequence <= session.last_sequence
                        {
                            return false;
                        }
                        if !session.alive(now) {
                            stop_now = true;
                            return false;
                        }
                        match &command.action {
                            Action::SetWidths { widths } => {
                                let Some(changed) = session.apply_widths(widths) else {
                                    return false;
                                };
                                dirty = changed;
                            }
                            Action::Heartbeat => {}
                            Action::Stop => stop_now = true,
                        }
                        session.last_sequence = command.sequence;
                        session.last_heartbeat = now;
                        true
                    })
                    .unwrap_or(false);
                if stop_now {
                    stop_active();
                } else if !dirty.is_empty() {
                    // Relayout runs AFTER releasing the ACTIVE/Session borrow because
                    // Explorer synchronously invokes the clock sizing callback
                    // on this thread during WM_SETTINGCHANGE / WM_USER.
                    let timed_out = trigger_relayout_with(&dirty);
                    queue_relayout_retry(timed_out);
                }
                LRESULT::from(accepted)
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

fn stop_active() {
    let previous = ACTIVE
        .try_with(|cell| cell.try_borrow_mut().ok().and_then(|mut slot| slot.take()))
        .ok()
        .flatten();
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
        let _ = trigger_relayout_with(&dirty);
    }
}

fn stop_active_if_owner(owner: &Owner) {
    let matches_owner = ACTIVE
        .try_with(|cell| {
            let Ok(active) = cell.try_borrow() else {
                return false;
            };
            let Some(session_rc) = active.as_ref() else {
                return false;
            };
            session_rc
                .try_borrow()
                .map(|s| s.owner == *owner)
                .unwrap_or(false)
        })
        .unwrap_or(false);
    if matches_owner {
        stop_active();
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
        if crate::class_name(bar) != expected_bar {
            return None;
        }
        let parent = GetParent(clock);
        if parent.is_null() || IsWindow(parent) == 0 {
            return None;
        }
        let clock_class = crate::class_name(clock);
        let parent_class = crate::class_name(parent);
        if !secondary {
            (clock_class == "TrayClockWClass"
                && parent_class == "TrayNotifyWnd"
                && GetParent(parent) == bar)
                .then_some(parent)
        } else if clock_class == "ClockButton"
            && parent == bar
            && parent_class == "Shell_SecondaryTrayWnd"
        {
            Some(parent)
        } else if clock_class == "TrayClockWClass"
            && parent_class == "TrayNotifyWnd"
            && GetParent(parent) == bar
        {
            // StartAllBack hosts secondary clocks inside a secondary TrayNotifyWnd.
            Some(parent)
        } else {
            None
        }
    }
}

unsafe fn prepare(request: &Prepare) -> Result<Reply, String> {
    unsafe {
        let Some(_preparing) = PreparingGuard::try_enter() else {
            return Err("经典任务栏正在准备会话，请稍后重试".into());
        };

        // Pre-validate every requested target before pinning the DLL or patching
        // Explorer's .text section, so invalid requests have zero side effects.
        let mut validated = Vec::with_capacity(request.targets.len());
        let mut clock_module: HMODULE = null_mut();
        for target in &request.targets {
            let bar = target.taskbar as HWND;
            let clock = target.clock as HWND;
            let Some(parent) = validate_target(bar, clock, target.secondary) else {
                return Err("部分经典任务栏窗口已经失效".into());
            };
            let owner_mod = clock_module_handle(clock);
            if owner_mod.is_null() {
                return Err("无法定位经典时钟所属模块".into());
            }
            if clock_module.is_null() {
                clock_module = owner_mod;
            } else if clock_module != owner_mod {
                return Err("多个经典时钟属于不同模块，已跳过挂接".into());
            }
            validated.push((target, bar, clock, parent));
        }

        let hook_kind = match locate_calc_min_size(clock_module) {
            Ok(target_addr) => Ok((HookKind::MinHook, Some(target_addr))),
            Err(locate_err) => {
                let all_message_sized = !validated.is_empty()
                    && validated.iter().all(|&(_, bar, clock, parent)| {
                        probe_calc_min_size_message(bar, parent, clock, clock_module)
                    });
                if all_message_sized {
                    Ok((HookKind::MessageSubclass, None))
                } else {
                    Err(locate_err)
                }
            }
        }?;

        let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, request.owner.process_id);
        if process.is_null() {
            return Err("无法监视经典任务栏宿主进程".into());
        }
        let receiver = request.owner.receiver as HWND;
        let mut receiver_pid = 0;
        let receiver_alive = WaitForSingleObject(process, 0) == WAIT_TIMEOUT
            && GetWindowThreadProcessId(receiver, &mut receiver_pid) != 0
            && receiver_pid == request.owner.process_id
            && crate::class_name(receiver) == CLASSIC_RECEIVER_CLASS;
        if !receiver_alive {
            CloseHandle(process);
            return Err("经典任务栏宿主进程已退出或句柄不匹配".into());
        }

        let mut module = null_mut();
        if GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
            crate::LiteTrayCallWndProc as *const u16,
            &mut module,
        ) == 0
        {
            CloseHandle(process);
            return Err("无法保持经典任务栏适配模块生命周期".into());
        }

        let (hook_kind, minhook_target) = hook_kind;
        if let Some(target_addr) = minhook_target
            && let Err(error) = ensure_minhook_installed(clock_module, target_addr)
        {
            CloseHandle(process);
            return Err(error);
        }

        stop_active();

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

        let mut clocks: HashMap<usize, AttachedClock> = HashMap::new();
        let mut attached = Vec::with_capacity(validated.len());
        let mut dirty = Vec::with_capacity(validated.len());
        let mut failure = None;
        for (target, bar, clock, parent) in validated {
            // Re-check after stop_active() relayout message pump.
            if validate_target(bar, clock, target.secondary) != Some(parent) {
                failure = Some("部分经典任务栏窗口已经失效".into());
                break;
            }
            let subclassed = if hook_kind == HookKind::MessageSubclass {
                if SetWindowSubclass(clock, Some(clock_size_subclass_proc), CLOCK_SUBCLASS_ID, 0)
                    == 0
                {
                    failure = Some("无法挂接经典任务栏时钟尺寸消息".into());
                    break;
                }
                true
            } else {
                false
            };
            let mirror = if target.mirror && parent == bar {
                match mirror::Tray::create(bar, clock, module) {
                    Ok(tray) => Some(tray),
                    Err(error) => {
                        if subclassed {
                            RemoveWindowSubclass(
                                clock,
                                Some(clock_size_subclass_proc),
                                CLOCK_SUBCLASS_ID,
                            );
                        }
                        failure = Some(error);
                        break;
                    }
                }
            } else {
                None
            };
            clocks.insert(
                clock as usize,
                AttachedClock {
                    taskbar: bar,
                    parent,
                    clock,
                    secondary: target.secondary,
                    width: target.width,
                    mirror,
                    subclassed,
                },
            );
            attached.push(target.clock);
            dirty.push((parent, bar, hook_kind));
        }
        if let Some(error) = failure {
            for (_, entry) in clocks.drain() {
                if entry.subclassed && IsWindow(entry.clock) != 0 {
                    RemoveWindowSubclass(
                        entry.clock,
                        Some(clock_size_subclass_proc),
                        CLOCK_SUBCLASS_ID,
                    );
                }
                if let Some(tray) = entry.mirror {
                    tray.close();
                }
            }
            KillTimer(endpoint, WATCHDOG_TIMER);
            DestroyWindow(endpoint);
            UnregisterClassW(class.as_ptr(), instance);
            CloseHandle(process);
            return Err(error);
        }

        let session = Rc::new(RefCell::new(Session {
            owner: request.owner.clone(),
            process,
            endpoint,
            class,
            hook_kind,
            last_sequence: 0,
            last_heartbeat: GetTickCount64(),
            clocks,
            pending_relayout: Vec::new(),
            stopped: false,
        }));
        let previous = ACTIVE
            .try_with(|cell| cell.borrow_mut().replace(session))
            .ok()
            .flatten();
        drop(previous);
        let timed_out = trigger_relayout_with(&dirty);
        queue_relayout_retry(timed_out);
        Ok(Reply {
            version: VERSION,
            owner: request.owner.clone(),
            endpoint: endpoint as u64,
            attached,
            error: None,
        })
    }
}

pub(crate) unsafe fn request(taskbar: HWND, sender: HWND, data: isize) -> bool {
    unsafe {
        let copy = &*(data as *const COPYDATASTRUCT);
        if copy.dwData != CLASSIC_PREPARE_TAG {
            return false;
        }
        if copy.cbData == 0
            || copy.cbData as usize > litetray_adapter_protocol::MAX_REQUEST
            || copy.lpData.is_null()
        {
            return true;
        }
        let bytes =
            std::slice::from_raw_parts(copy.lpData.cast::<u8>(), copy.cbData as usize).to_vec();
        let Ok(request) = Prepare::decode(&bytes) else {
            return true;
        };
        let mut pid = 0;
        GetWindowThreadProcessId(sender, &mut pid);
        if sender as u64 != request.owner.receiver
            || pid != request.owner.process_id
            || crate::class_name(sender) != CLASSIC_RECEIVER_CLASS
            || !crate::same_installation(pid)
            || !request.targets.iter().any(|t| t.taskbar == taskbar as u64)
        {
            return true;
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
            if reply.error.is_none() {
                stop_active_if_owner(&request.owner);
            }
            return true;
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
        match &reply.error {
            Some(error) => crate::events::record("classic prepare refused", error),
            None if sent == 0 => crate::events::record(
                "classic prepare reply failed",
                "receiver unavailable or timed out",
            ),
            None if accepted != 1 => crate::events::record(
                "classic prepare reply rejected",
                "receiver did not accept the session",
            ),
            None => crate::events::record("classic prepared", "session active"),
        }
        if (sent == 0 || accepted != 1) && reply.error.is_none() {
            stop_active_if_owner(&request.owner);
        }
        true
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
    fn exported_calc_min_size_verification_matches_ep_taskbar_and_rejects_noise() {
        let mut ep_prologue = vec![0x90u8; 0x80];
        ep_prologue[0x23..0x27].copy_from_slice(&[0x48, 0x8b, 0x49, 0x08]); // mov rcx, [rcx+8]
        ep_prologue[0x27..0x2c].copy_from_slice(&[0xba, 0xf0, 0xff, 0xff, 0xff]); // mov edx, -16
        ep_prologue[0x35..0x39].copy_from_slice(&[0x0f, 0xba, 0xe0, 0x1c]); // bt eax, 0x1c
        assert!(verify_exported_calc_min_size(&ep_prologue));
        assert!(!verify_exported_calc_min_size(&[0x90u8; 0x80]));
        assert!(!verify_exported_calc_min_size(&ep_prologue[..0x30]));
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

        // RUNTIME_FUNCTION_INDIRECT (bit 0) resolves back to the primary entry.
        let mut indirect = synthetic_pe64(&body, 0x10, false);
        // Primary entry at 0x2000: 0x1010..0x1030 -> unwind 0x3000
        indirect[0x2004..0x2008].copy_from_slice(&0x1030u32.to_le_bytes());
        // Cold fragment at 0x200c: 0x1030..0x1190 -> indirect pointer 0x2000 | 1
        indirect[0x200c..0x2010].copy_from_slice(&0x1030u32.to_le_bytes());
        indirect[0x2010..0x2014].copy_from_slice(&0x1190u32.to_le_bytes());
        indirect[0x2014..0x2018].copy_from_slice(&(0x2000u32 | 1).to_le_bytes());
        assert_eq!(find_calculate_minimum_size_rva(&indirect).unwrap(), 0x1010);

        // Cold fragment placed before primary entry is rejected (hit_rva < entry).
        let mut cold_before = synthetic_pe64(&body, 0x10, false);
        // Fragment at 0x1010..0x1100 points indirectly to primary at 0x1100..0x1190.
        cold_before[0x2000..0x2004].copy_from_slice(&0x1010u32.to_le_bytes());
        cold_before[0x2004..0x2008].copy_from_slice(&0x1100u32.to_le_bytes());
        cold_before[0x2008..0x200c].copy_from_slice(&(0x200cu32 | 1).to_le_bytes());
        cold_before[0x200c..0x2010].copy_from_slice(&0x1100u32.to_le_bytes());
        cold_before[0x2010..0x2014].copy_from_slice(&0x1190u32.to_le_bytes());
        cold_before[0x2014..0x2018].copy_from_slice(&0x3000u32.to_le_bytes());
        assert!(find_calculate_minimum_size_rva(&cold_before).is_err());

        // Pattern spanning across a RUNTIME_FUNCTION boundary is rejected.
        let mut split = synthetic_pe64(&body, 0x10, false);
        // End the function right before OFF_TIME at 0x10a0.
        split[0x2004..0x2008].copy_from_slice(&0x1098u32.to_le_bytes());
        assert!(find_calculate_minimum_size_rva(&split).is_err());
    }

    #[test]
    fn total_reservation_caps_against_taskbar_width_without_shrinking_native() {
        assert_eq!(cap_reserved_total(73, 240, 1920), 240);
        assert_eq!(cap_reserved_total(73, 1200, 1280), 896);
        assert_eq!(cap_reserved_total(120, 200, 100), 120);
        assert_eq!(cap_reserved_total(73, 240, 0), 240);
    }

    #[test]
    fn packed_clock_size_round_trips_and_clamps() {
        let packed = pack_packed_size(41, 21);
        assert_eq!(packed, 0x0015_0029);
        assert_eq!(unpack_packed_size(packed), (41, 21));

        let large = pack_packed_size(240, 30);
        assert_eq!(unpack_packed_size(large), (240, 30));

        // Negative or oversized inputs clamp cleanly within u16 bounds.
        assert_eq!(unpack_packed_size(pack_packed_size(-5, 99999)), (0, 0xffff));
    }
}
