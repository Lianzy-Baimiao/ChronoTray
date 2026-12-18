//! Replay pointer + gesture events through the production delegates on a real
//! hidden XAML element. The point fixture supplies only OS event properties;
//! publishing, hit testing, geometry and Handled are the production paths.
use super::*;
use windows_sys::core::{HSTRING, IID_IInspectable, IInspectable_Vtbl};

#[derive(Clone, Copy)]
enum NodeKind {
    Args,
    Point,
    Properties,
    Device,
}
struct Event {
    update: PointerUpdateKind,
    id: u32,
    device: PointerDeviceType,
    x: f32,
    handled: Cell<bool>,
}
#[repr(C)]
struct Node {
    table: *const c_void,
    refs: Cell<u32>,
    kind: NodeKind,
    event: Rc<Event>,
}
unsafe extern "system" fn query_node(
    this: *mut c_void,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> i32 {
    unsafe {
        if iid.is_null() || out.is_null() {
            return E_POINTER;
        }
        *out = null_mut();
        let node = &*(this as *const Node);
        let expected = match node.kind {
            NodeKind::Args => IID_IPointerRoutedEventArgs,
            NodeKind::Point => IID_IPointerPoint,
            NodeKind::Properties => IID_IPointerPointProperties,
            NodeKind::Device => IID_IPointerDevice,
        };
        if !guid_eq(*iid, expected)
            && !guid_eq(*iid, IID_IUnknown)
            && !guid_eq(*iid, IID_IInspectable)
        {
            return E_NOINTERFACE;
        }
        *out = this;
        retain_node(this);
        S_OK
    }
}
unsafe extern "system" fn retain_node(this: *mut c_void) -> u32 {
    unsafe {
        let n = &*(this as *const Node);
        let refs = n.refs.get() + 1;
        n.refs.set(refs);
        refs
    }
}
unsafe extern "system" fn release_node(this: *mut c_void) -> u32 {
    unsafe {
        let n = &*(this as *const Node);
        let refs = n.refs.get() - 1;
        n.refs.set(refs);
        if refs == 0 {
            drop(Box::from_raw(this as *mut Node));
        }
        refs
    }
}
unsafe extern "system" fn iids(_: *mut c_void, count: *mut u32, out: *mut *mut GUID) -> i32 {
    unsafe {
        *count = 0;
        *out = null_mut();
    }
    S_OK
}
unsafe extern "system" fn name(_: *mut c_void, out: *mut HSTRING) -> i32 {
    unsafe {
        *out = null_mut();
    }
    S_OK
}
unsafe extern "system" fn trust(_: *mut c_void, out: *mut i32) -> i32 {
    unsafe {
        *out = 0;
    }
    S_OK
}
const BASE: IInspectable_Vtbl = IInspectable_Vtbl {
    base: IUnknown_Vtbl {
        QueryInterface: query_node,
        AddRef: retain_node,
        Release: release_node,
    },
    GetIids: iids,
    GetRuntimeClassName: name,
    GetTrustLevel: trust,
};
unsafe extern "system" fn handled(this: *mut c_void, out: *mut bool) -> i32 {
    unsafe {
        *out = (&*(this as *const Node)).event.handled.get();
    }
    S_OK
}
unsafe extern "system" fn set_handled(this: *mut c_void, value: bool) -> i32 {
    unsafe {
        (&*(this as *const Node)).event.handled.set(value);
    }
    S_OK
}
unsafe extern "system" fn current(this: *mut c_void, _: *mut c_void, out: *mut *mut c_void) -> i32 {
    unsafe {
        *out = node(NodeKind::Point, (*(this as *const Node)).event.clone());
    }
    S_OK
}
// A replay has no live OS pointer to capture. Exercise the fallback route.
unsafe extern "system" fn no_pointer(_: *mut c_void, out: *mut *mut c_void) -> i32 {
    unsafe { *out = null_mut() };
    S_OK
}
unsafe extern "system" fn position(this: *mut c_void, out: *mut Point) -> i32 {
    unsafe {
        *out = Point {
            X: (&*(this as *const Node)).event.x,
            Y: 1.,
        };
    }
    S_OK
}
unsafe extern "system" fn device(this: *mut c_void, out: *mut *mut c_void) -> i32 {
    unsafe {
        *out = node(NodeKind::Device, (*(this as *const Node)).event.clone());
    }
    S_OK
}
unsafe extern "system" fn device_type(this: *mut c_void, out: *mut PointerDeviceType) -> i32 {
    unsafe {
        *out = (&*(this as *const Node)).event.device;
    }
    S_OK
}
unsafe extern "system" fn pointer_id(this: *mut c_void, out: *mut u32) -> i32 {
    unsafe {
        *out = (&*(this as *const Node)).event.id;
    }
    S_OK
}
#[repr(C)]
struct DeviceTable {
    base: IInspectable_Vtbl,
    device_type: unsafe extern "system" fn(*mut c_void, *mut PointerDeviceType) -> i32,
    unused: [usize; 5],
}
static DEVICE: DeviceTable = DeviceTable {
    base: BASE,
    device_type,
    unused: [0; 5],
};
unsafe extern "system" fn properties(this: *mut c_void, out: *mut *mut c_void) -> i32 {
    unsafe {
        *out = node(NodeKind::Properties, (*(this as *const Node)).event.clone());
    }
    S_OK
}
unsafe extern "system" fn update(this: *mut c_void, out: *mut PointerUpdateKind) -> i32 {
    unsafe {
        *out = (&*(this as *const Node)).event.update;
    }
    S_OK
}
#[repr(C)]
struct ArgsTable {
    base: IInspectable_Vtbl,
    pointer: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32,
    modifiers: usize,
    handled: unsafe extern "system" fn(*mut c_void, *mut bool) -> i32,
    set_handled: unsafe extern "system" fn(*mut c_void, bool) -> i32,
    current: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> i32,
    intermediate: usize,
}
#[repr(C)]
struct PointTable {
    base: IInspectable_Vtbl,
    device: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32,
    position: unsafe extern "system" fn(*mut c_void, *mut Point) -> i32,
    raw: usize,
    id: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
    unused: [usize; 3],
    properties: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32,
}
#[repr(C)]
struct PropertiesTable {
    base: IInspectable_Vtbl,
    unused: [usize; 21],
    update: unsafe extern "system" fn(*mut c_void, *mut PointerUpdateKind) -> i32,
    trailing: [usize; 2],
}
static ARGS: ArgsTable = ArgsTable {
    base: BASE,
    pointer: no_pointer,
    modifiers: 0,
    handled,
    set_handled,
    current,
    intermediate: 0,
};
static POINT: PointTable = PointTable {
    base: BASE,
    device,
    position,
    raw: 0,
    id: pointer_id,
    unused: [0; 3],
    properties,
};
static PROPERTIES: PropertiesTable = PropertiesTable {
    base: BASE,
    unused: [0; 21],
    update,
    trailing: [0; 2],
};
fn node(kind: NodeKind, event: Rc<Event>) -> *mut c_void {
    let table = match kind {
        NodeKind::Args => &ARGS as *const _ as _,
        NodeKind::Point => &POINT as *const _ as _,
        NodeKind::Properties => &PROPERTIES as *const _ as _,
        NodeKind::Device => &DEVICE as *const _ as _,
    };
    Box::into_raw(Box::new(Node {
        table,
        refs: Cell::new(1),
        kind,
        event,
    }))
    .cast()
}
fn pointer(
    sub: &Subscription,
    element: &Object,
    kind: EventKind,
    update: PointerUpdateKind,
) -> Result<bool, String> {
    pointer_at(sub, element, kind, update, 42, PointerDeviceType::Mouse, 1.)
}
fn pointer_at(
    sub: &Subscription,
    element: &Object,
    kind: EventKind,
    update: PointerUpdateKind,
    id: u32,
    device: PointerDeviceType,
    x: f32,
) -> Result<bool, String> {
    let event = Rc::new(Event {
        update,
        id,
        device,
        x,
        handled: Cell::new(false),
    });
    let args = unsafe { Object::owned(node(NodeKind::Args, event.clone()))? };
    let delegate = handler(sub.context.clone(), kind)?;
    unsafe {
        check(
            (delegate.table::<HandlerTable>().invoke)(delegate.raw(), element.raw(), args.raw()),
            "Replay pointer",
        )?;
    }
    Ok(event.handled.get())
}
pub(super) fn run(element: &Object, island: HWND, owner: Owner) -> Result<(), String> {
    use std::mem::{offset_of, size_of};
    assert_eq!(
        size_of::<ArgsTable>(),
        size_of::<IPointerRoutedEventArgs_Vtbl>()
    );
    assert_eq!(
        offset_of!(ArgsTable, current),
        offset_of!(IPointerRoutedEventArgs_Vtbl, GetCurrentPoint)
    );
    assert_eq!(size_of::<PointTable>(), size_of::<IPointerPoint_Vtbl>());
    assert_eq!(size_of::<DeviceTable>(), size_of::<IPointerDevice_Vtbl>());
    assert_eq!(
        offset_of!(PointTable, id),
        offset_of!(IPointerPoint_Vtbl, PointerId)
    );
    assert_eq!(
        offset_of!(PointTable, properties),
        offset_of!(IPointerPoint_Vtbl, Properties)
    );
    assert_eq!(
        size_of::<PropertiesTable>(),
        size_of::<IPointerPointProperties_Vtbl>()
    );
    assert_eq!(
        offset_of!(PropertiesTable, update),
        offset_of!(IPointerPointProperties_Vtbl, PointerUpdateKind)
    );
    for calendar in [false, true] {
        let events = Rc::new(RefCell::new(Vec::new()));
        let seen = events.clone();
        let accepting = Rc::new(Cell::new(true));
        let accepted = accepting.clone();
        let reply = Rc::new(Cell::new(true));
        let acknowledged = reply.clone();
        let sub = Subscription::prepare_with_options(
            element,
            island,
            owner.clone(),
            1,
            Sequence::new(),
            Options {
                calendar,
                volume_scroll: true,
                volume_mute: true,
            },
            move |event| {
                if !accepted.get() {
                    return false;
                }
                seen.borrow_mut().push(event.input);
                acknowledged.get()
            },
        )?;
        sub.activate()?;
        let tap = sub.probe()?;
        let down = PointerUpdateKind::LeftButtonPressed;
        let up = PointerUpdateKind::LeftButtonReleased;
        let press = || pointer(&sub, element, EventKind::Press, down);
        let release = || pointer(&sub, element, EventKind::Release, up);
        let expected = if calendar {
            vec![Input::Pointer]
        } else {
            vec![]
        };
        for follow_up in [false, true, false, true] {
            events.borrow_mut().clear();
            if press()? || release()? != calendar || *events.borrow() != expected {
                return Err("时钟左键在内部按下和松开，缺少 Tapped 时单击丢失".into());
            }
            if follow_up && (tap.invoke()? != calendar || *events.borrow() != expected) {
                return Err("时钟松手后又重复展开日历".into());
            }
        }
        events.borrow_mut().clear();
        reply.set(false);
        press()?;
        if release()? {
            return Err("没有回执的松手不应标为已处理".into());
        }
        reply.set(true);
        if tap.invoke()? || *events.borrow() != expected {
            return Err("松手回执丢失时，Tapped 重复发布同一次点击".into());
        }
        events.borrow_mut().clear();
        press()?;
        pointer(&sub, element, EventKind::Cancel, PointerUpdateKind::Other)?;
        if release()? || !events.borrow().is_empty() {
            return Err("取消指针操作后仍然展开日历".into());
        }
        if tap.invoke()? != calendar || !events.borrow().is_empty() {
            return Err("取消鼠标点击后的迟到 Tapped 触发日历".into());
        }
        for (id, x) in [(43, 1.), (42, -1.)] {
            press()?;
            if pointer_at(
                &sub,
                element,
                EventKind::Release,
                up,
                id,
                PointerDeviceType::Mouse,
                x,
            )? || release()?
                || !events.borrow().is_empty()
            {
                return Err("错误指针或区域外松手触发日历".into());
            }
            if tap.invoke()? != calendar || !events.borrow().is_empty() {
                return Err("无效松手后的迟到 Tapped 触发日历".into());
            }
        }
        for device in [PointerDeviceType::Touch, PointerDeviceType::Pen] {
            events.borrow_mut().clear();
            if pointer_at(&sub, element, EventKind::Press, down, 42, device, 1.)?
                || pointer_at(&sub, element, EventKind::Release, up, 42, device, 1.)?
                || tap.invoke()? != calendar
                || *events.borrow() != expected
            {
                return Err("触摸或笔未按系统手势处理".into());
            }
        }
        events.borrow_mut().clear();
        press()?;
        if tap.invoke()? != calendar || release()? || *events.borrow() != expected {
            return Err("时钟先收到 Tapped 后松手时重复处理".into());
        }
        for _ in 0..10 {
            events.borrow_mut().clear();
            if !pointer(
                &sub,
                element,
                EventKind::Press,
                PointerUpdateKind::MiddleButtonPressed,
            )? || *events.borrow() != vec![Input::VolumeMute]
            {
                return Err("中键回归：静音按下未被处理".into());
            }
            // A handled press and any subsequent gesture events must produce
            // only one mute command, including native-calendar mode.
            for _ in 0..3 {
                if !tap.invoke()? || *events.borrow() != vec![Input::VolumeMute] {
                    return Err(format!(
                        "中键回归：静音后又展开日历，事件={:?}",
                        events.borrow()
                    ));
                }
            }
            // New primary input must open normally even if a prior middle
            // gesture was cancelled and never generated Tapped.
            for primary in [
                PointerUpdateKind::LeftButtonPressed,
                PointerUpdateKind::Other,
            ] {
                events.borrow_mut().clear();
                pointer(
                    &sub,
                    element,
                    EventKind::Press,
                    PointerUpdateKind::MiddleButtonPressed,
                )?;
                if pointer(&sub, element, EventKind::Press, primary)? {
                    return Err("中键回归：左键／触摸按下被错误消费".into());
                }
                if tap.invoke()? != calendar {
                    return Err("中键回归：下一次正常点击失效".into());
                }
                let expected = if calendar {
                    vec![Input::VolumeMute, Input::Pointer]
                } else {
                    vec![Input::VolumeMute]
                };
                if *events.borrow() != expected {
                    return Err("中键回归：后续主点击事件不匹配".into());
                }
            }
        }
        // Rejected delivery must not claim a mute occurred or consume native
        // behavior. A retained delegate after suspension remains inert.
        events.borrow_mut().clear();
        accepting.set(false);
        if pointer(
            &sub,
            element,
            EventKind::Press,
            PointerUpdateKind::MiddleButtonPressed,
        )? || tap.invoke()?
            || !events.borrow().is_empty()
        {
            return Err("中键回归：发送失败仍吞掉点击".into());
        }
        accepting.set(true);
        pointer(
            &sub,
            element,
            EventKind::Press,
            PointerUpdateKind::MiddleButtonPressed,
        )?;
        sub.suspend();
        if tap.invoke()? {
            return Err("中键回归：停用后仍消费点击".into());
        }
        sub.activate()?;
        // Tray model refresh temporarily suspends and resumes the same input
        // subscription. It must not turn a held middle gesture into a click.
        if !tap.invoke()? {
            return Err("中键回归：托盘刷新后中键继续交给系统日历".into());
        }
        if *events.borrow() != vec![Input::VolumeMute] {
            return Err("中键回归：托盘刷新后中键又展开日历".into());
        }
        pointer(
            &sub,
            element,
            EventKind::Press,
            PointerUpdateKind::LeftButtonPressed,
        )?;
        if tap.invoke()? != calendar {
            return Err("中键回归：托盘刷新后左键失效".into());
        }
    }
    Ok(())
}
