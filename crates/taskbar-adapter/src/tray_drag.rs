//! Native drag targets include every loaded NotifyIconView. Never redirect
//! one of them to the preferred monitor as for a notification-area query.
use super::*;
use crate::tray_symbols::DragAddresses;
use windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace;

pub(super) static RECT_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static SCALE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static SCALE_CALLERS: OnceLock<[usize; 3]> = OnceLock::new();

pub(super) fn add_entries(
    entries: &mut Vec<Entry>,
    addresses: DragAddresses,
) -> Result<(), String> {
    SCALE_CALLERS
        .set(addresses.scale_callers)
        .map_err(|_| "重复注册托盘拖动坐标")?;
    entries.push(screen_rect_entry(
        TrayAbi::SystemTrayDragDropBorrowedCoordinatesX64V1,
        addresses.bounds,
    ));
    entries.push(Entry {
        target: addresses.scale,
        detour: drag_scale as *const () as usize,
        original: &SCALE_ORIGINAL,
        arguments: 1,
    });
    Ok(())
}

fn active_popup() -> Option<PopupAnchor> {
    let anchor = (*OVERFLOW.lock().ok()?)?;
    let popup = anchor.popup as HWND;
    unsafe {
        if popup.is_null()
            || IsWindowVisible(popup) == 0
            || GetPropW(popup, wide(OVERFLOW_POPUP_PROPERTY).as_ptr()) != overflow_popup_tag()
            || MonitorFromWindow(popup, MONITOR_DEFAULTTONEAREST) as usize != anchor.monitor
            || !anchor_is_current(&anchor)
        {
            return None;
        }
    }
    Some(anchor)
}

pub(super) fn bounds(state: &Runtime, element: &Object, native: HWND) -> Result<RECT, String> {
    if let Ok(index) = state.owner(element) {
        let host = &state.hosts[index];
        host.binding.validate()?;
        return screen_bounds(element, host.binding.window());
    }
    // The overflow owns a separate XAML root, outside both taskbar trees.
    if let Some(anchor) = active_popup()
        && unsafe { GetAncestor(native, GA_ROOT) } as usize == anchor.popup
    {
        return screen_bounds(element, native);
    }
    Err("拖动目标不属于当前托盘".into())
}

#[inline(always)]
fn caller_address() -> Option<usize> {
    let mut caller = null_mut();
    let frames = unsafe { RtlCaptureStackBackTrace(1, 1, &mut caller, null_mut()) };
    (frames == 1).then_some(caller as usize)
}

// DisplayInformation is shared by the thread. Use the secondary DPI only for
// the three verified drag consumers while the relocated overflow is visible.
// The borrowed target rectangle has its own XamlRoot scale in bounds().
#[inline(never)]
unsafe extern "system" fn drag_scale(display: *mut c_void) -> f64 {
    unsafe {
        let original: unsafe extern "system" fn(*mut c_void) -> f64 =
            std::mem::transmute(SCALE_ORIGINAL.load(Ordering::Acquire));
        let native = original(display);
        if runtime().is_none()
            || !OVERFLOW
                .lock()
                .is_ok_and(|a| a.is_some_and(|a| a.popup != 0))
        {
            return native;
        }
        let Some(caller) = caller_address() else {
            return native;
        };
        if !SCALE_CALLERS
            .get()
            .is_some_and(|sites| sites.contains(&caller))
        {
            return native;
        }
        active_popup().map_or(native, |anchor| {
            scale(native, anchor.source_dpi, anchor.target_dpi)
        })
    }
}

fn scale(native: f64, source_dpi: u32, target_dpi: u32) -> f64 {
    if source_dpi != target_dpi
        && (96..=768).contains(&target_dpi)
        && (native * 96. - f64::from(source_dpi)).abs() < 0.5
    {
        f64::from(target_dpi) / 96.
    } else {
        native
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_filter_identifies_the_immediate_native_caller() {
        #[inline(never)]
        extern "system" fn probe() -> usize {
            caller_address().unwrap_or_default()
        }
        #[inline(never)]
        extern "system" fn consumer() -> usize {
            std::hint::black_box(probe())
        }
        let start = consumer as *const () as usize;
        assert!((start..start + 128).contains(&consumer()));
    }

    #[test]
    fn overflow_drag_hotspot_and_release_follow_the_same_physical_pointer() {
        for (left, top) in [(-2560, -400), (1920, 120), (0, -2160), (0, 1080)] {
            for (primary, secondary) in [(96, 144), (120, 144), (192, 96), (144, 120), (96, 96)] {
                let native = f64::from(primary) / 96.;
                let expected = f64::from(secondary) / 96.;
                let actual = scale(native, primary, secondary);
                let drop_center = (
                    left + (96. * expected) as i32,
                    top + (220. * expected) as i32,
                );
                let pointer = (left + (96. * actual) as i32, top + (220. * actual) as i32);
                assert_eq!(pointer, drop_center);
                assert_eq!((32. * actual) as i32, secondary as i32 / 3);
                assert_eq!(
                    pointer.1 - (16. * actual) as i32,
                    drop_center.1 - (16. * expected) as i32
                );
                assert_eq!(scale(expected, primary, secondary), expected);
            }
        }
        assert_eq!(scale(2., 96, 144), 2.);
        assert_eq!(scale(1., 96, 0), 1.);
    }
}
