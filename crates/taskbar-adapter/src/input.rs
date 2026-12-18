//! Scoped XAML input handlers. Geometry is sampled on the owning UI thread;
//! publishing must be bounded and nonblocking. No Explorer discovery occurs.
use crate::{
    xaml::{Object, check},
    xaml_abi::*,
};
use litetray_adapter_protocol::{
    VERSION,
    activation::{Activation, Input, Options, Rect},
    clock::Owner,
};
use std::{
    cell::{Cell, RefCell},
    ffi::c_void,
    ptr::null_mut,
    rc::Rc,
    sync::atomic::{AtomicU32, Ordering},
};
use windows_sys::{
    Win32::{
        Foundation::*, Graphics::Gdi::ClientToScreen, System::Threading::GetCurrentThreadId,
        UI::WindowsAndMessaging::*,
    },
    core::{GUID, IID_IUnknown, IUnknown_Vtbl},
};
mod pointer_checks;

const IID_TAPPED: GUID = GUID::from_u128(0x68d940cc_9ff0_49ce_b141_3f07ec477b97);
const IID_KEY: GUID = GUID::from_u128(0x7c63d2e5_7a0e_4e12_b96a_7715aa6ff1c8);
// Windows.UI.Xaml.winmd: Windows.UI.Xaml.Input.PointerEventHandler.
const IID_POINTER: GUID = GUID::from_u128(0xe4385929_c004_4bcf_8970_359486e39f88);
static LIVE_HANDLERS: AtomicU32 = AtomicU32::new(0);
#[repr(C)]
struct HandlerTable {
    base: IUnknown_Vtbl,
    invoke: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) -> i32,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum EventKind {
    Tap,
    Key,
    Wheel,
    Press,
    Release,
    Cancel,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Gesture {
    Idle,
    LeftDown(u32),
    Unconfirmed,
    Consumed,
}

#[derive(Default)]
struct ClickCounts {
    pressed: u64,
    captured: u64,
    release_events: u64,
    released: u64,
    tapped: u64,
    accepted: u64,
    unconfirmed: u64,
}
thread_local! { static CLICKS: RefCell<ClickCounts> = RefCell::default(); }

pub(crate) fn click_counts() -> serde_json::Value {
    CLICKS.with_borrow(|counts| {
        serde_json::json!({
            "mouse_down": counts.pressed,
            "mouse_captured": counts.captured,
            "release_events": counts.release_events,
            "mouse_up_inside": counts.released,
            "tapped": counts.tapped,
            "accepted": counts.accepted,
            "unconfirmed": counts.unconfirmed,
        })
    })
}

#[repr(C)]
struct Handler {
    table: &'static HandlerTable,
    refs: AtomicU32,
    kind: EventKind,
    context: Rc<Context>,
}
struct Context {
    thread: u32,
    active: Cell<bool>,
    sequence: Rc<Sequence>,
    clock_id: u64,
    owner: Owner,
    island: HWND,
    publish: Box<dyn Fn(Activation) -> bool>,
    options: Options,
    gesture: Cell<Gesture>,
}
/// Shared by every clock in one session. The busy flag prevents nested native
/// events from publishing the same sequence while a callback pumps messages.
#[derive(Default)]
pub struct Sequence {
    value: Cell<u64>,
    busy: Cell<bool>,
}
impl Sequence {
    pub fn new() -> Rc<Self> {
        Rc::new(Self::default())
    }
}
struct DispatchGuard(Rc<Sequence>);
impl Drop for DispatchGuard {
    fn drop(&mut self) {
        self.0.busy.set(false);
    }
}
unsafe extern "system" fn query(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> i32 {
    unsafe {
        if out.is_null() || iid.is_null() {
            return E_POINTER;
        }
        *out = null_mut();
        let handler = &*(this as *const Handler);
        let expected = match handler.kind {
            EventKind::Tap => IID_TAPPED,
            EventKind::Key => IID_KEY,
            _ => IID_POINTER,
        };
        if !guid_eq(*iid, IID_IUnknown) && !guid_eq(*iid, expected) {
            return E_NOINTERFACE;
        }
        *out = this;
        add_ref(this);
        S_OK
    }
}
unsafe extern "system" fn add_ref(this: *mut c_void) -> u32 {
    unsafe {
        (&*(this as *const Handler))
            .refs
            .fetch_add(1, Ordering::Relaxed)
            + 1
    }
}
unsafe extern "system" fn release(this: *mut c_void) -> u32 {
    unsafe {
        let remaining = (&*(this as *const Handler))
            .refs
            .fetch_sub(1, Ordering::AcqRel)
            - 1;
        if remaining == 0 {
            LIVE_HANDLERS.fetch_sub(1, Ordering::Relaxed);
            drop(Box::from_raw(this as *mut Handler));
        }
        remaining
    }
}
unsafe extern "system" fn invoke(this: *mut c_void, sender: *mut c_void, args: *mut c_void) -> i32 {
    unsafe {
        let handler = &*(this as *const Handler);
        // Non-agile delegate: no apartment or native object may cross threads.
        if GetCurrentThreadId() != handler.context.thread {
            return RPC_E_WRONG_THREAD;
        }
        let context = handler.context.clone();
        let kind = handler.kind;
        if !context.active.get() || sender.is_null() || args.is_null() {
            return S_OK;
        }
        if context.sequence.busy.replace(true) {
            return S_OK;
        }
        let _dispatch = DispatchGuard(context.sequence.clone());
        // Errors leave the original system input behavior available. Never
        // propagate a failed geometry query through the shell's event route.
        let _ = dispatch(&context, kind, sender, args);
        S_OK
    }
}
static TABLE: HandlerTable = HandlerTable {
    base: IUnknown_Vtbl {
        QueryInterface: query,
        AddRef: add_ref,
        Release: release,
    },
    invoke,
};
fn handler(context: Rc<Context>, kind: EventKind) -> Result<Object, String> {
    LIVE_HANDLERS.fetch_add(1, Ordering::Relaxed);
    unsafe {
        Object::owned(
            Box::into_raw(Box::new(Handler {
                table: &TABLE,
                refs: AtomicU32::new(1),
                kind,
                context,
            }))
            .cast(),
        )
    }
}
unsafe fn dispatch(
    context: &Context,
    kind: EventKind,
    sender: *mut c_void,
    args: *mut c_void,
) -> Result<(), String> {
    unsafe {
        let args = Object::query_borrowed(
            args,
            match kind {
                EventKind::Tap => &IID_ITappedRoutedEventArgs,
                EventKind::Key => &IID_IKeyRoutedEventArgs,
                _ => &IID_IPointerRoutedEventArgs,
            },
        )?;
        let (handled, set_handled, input) = if kind == EventKind::Tap {
            let table = args.table::<ITappedRoutedEventArgs_Vtbl>();
            CLICKS.with_borrow_mut(|counts| counts.tapped += 1);
            // A missing reply does not prove that the receiver missed the
            // release. Leave default handling available without sending twice.
            if context.gesture.get() == Gesture::Unconfirmed {
                return Ok(());
            }
            // A handled mouse release or middle press may still be followed
            // by Tapped. Only the next press starts a new gesture.
            if context.gesture.get() == Gesture::Consumed {
                check(
                    (table.SetHandled)(args.raw(), true),
                    "Consume follow-up tap",
                )?;
                return Ok(());
            }
            (table.Handled, table.SetHandled, Input::Pointer)
        } else if kind == EventKind::Key {
            let table = args.table::<IKeyRoutedEventArgs_Vtbl>();
            let mut key = VirtualKey(0);
            check((table.Key)(args.raw(), &mut key), "Key")?;
            if key.0 != VirtualKey::Enter.0 && key.0 != VirtualKey::Space.0 {
                return Ok(());
            }
            let mut status: CorePhysicalKeyStatus = std::mem::zeroed();
            check((table.KeyStatus)(args.raw(), &mut status), "KeyStatus")?;
            if status.WasKeyDown {
                return Ok(());
            }
            (table.Handled, table.SetHandled, Input::Keyboard)
        } else {
            let table = args.table::<IPointerRoutedEventArgs_Vtbl>();
            if kind == EventKind::Press {
                context.gesture.set(Gesture::Idle);
            }
            if kind == EventKind::Cancel {
                if matches!(context.gesture.get(), Gesture::LeftDown(_)) {
                    context.gesture.set(Gesture::Consumed);
                }
                return Ok(());
            }
            if kind == EventKind::Release {
                CLICKS.with_borrow_mut(|counts| counts.release_events += 1);
            }
            let mut already = false;
            check((table.Handled)(args.raw(), &mut already), "Pointer handled")?;
            if already {
                return Ok(());
            }
            let Some(input) = pointer_input(context, &args, sender, kind)? else {
                return Ok(());
            };
            (table.Handled, table.SetHandled, input)
        };
        if !context.options.allows(input) {
            return Ok(());
        }
        let mut already = false;
        check(handled(args.raw(), &mut already), "Handled")?;
        if already {
            return Ok(());
        }
        let sender = Object::query_borrowed(sender, &IID_IUIElement)?;
        let anchor = bounds(&sender, context.island)?;
        let sequence = context
            .sequence
            .value
            .get()
            .checked_add(1)
            .ok_or("点击序号已用尽")?;
        let event = Activation {
            version: VERSION,
            owner: context.owner.clone(),
            sequence,
            clock_id: context.clock_id,
            source_window: context.island as u64,
            anchor,
            input,
        };
        event.validate()?;
        // The receiver may have committed this sequence even if the reply
        // timed out. Gaps are valid, but reusing a number can stall all clocks.
        context.sequence.value.set(sequence);
        let accepted = (context.publish)(event) && context.active.get();
        if input == Input::Pointer {
            CLICKS.with_borrow_mut(|counts| {
                if accepted {
                    counts.accepted += 1;
                } else {
                    counts.unconfirmed += 1;
                }
            });
            if context.active.get()
                && (kind == EventKind::Release
                    || matches!(context.gesture.get(), Gesture::LeftDown(_)))
            {
                context.gesture.set(if accepted {
                    Gesture::Consumed
                } else {
                    Gesture::Unconfirmed
                });
            }
        }
        if accepted {
            if input == Input::VolumeMute {
                context.gesture.set(Gesture::Consumed);
            }
            check(set_handled(args.raw(), true), "SetHandled")?;
        }
        Ok(())
    }
}
unsafe fn pointer_input(
    context: &Context,
    args: &Object,
    sender: *mut c_void,
    kind: EventKind,
) -> Result<Option<Input>, String> {
    unsafe {
        let pressed = if kind == EventKind::Release {
            let Gesture::LeftDown(id) = context.gesture.get() else {
                return Ok(None);
            };
            // A release outside the clock must also invalidate a late tap.
            context.gesture.set(Gesture::Consumed);
            Some(id)
        } else {
            None
        };
        let mut point = null_mut();
        let relative = Object::query_borrowed(sender, &IID_IUIElement)?;
        check(
            (args.table::<IPointerRoutedEventArgs_Vtbl>().GetCurrentPoint)(
                args.raw(),
                relative.raw(),
                &mut point,
            ),
            "GetCurrentPoint",
        )?;
        let point = Object::owned(point)?.query(&IID_IPointerPoint)?;
        let mut position: Point = std::mem::zeroed();
        check(
            (point.table::<IPointerPoint_Vtbl>().Position)(point.raw(), &mut position),
            "Pointer position",
        )?;
        let fe = Object::query_borrowed(sender, &IID_IFrameworkElement)?;
        let (mut width, mut height) = (0., 0.);
        check(
            (fe.table::<IFrameworkElement_Vtbl>().ActualWidth)(fe.raw(), &mut width),
            "Pointer width",
        )?;
        check(
            (fe.table::<IFrameworkElement_Vtbl>().ActualHeight)(fe.raw(), &mut height),
            "Pointer height",
        )?;
        if !(position.X >= 0.
            && position.Y >= 0.
            && (position.X as f64) < width
            && (position.Y as f64) < height)
        {
            return Ok(None);
        }
        let mut properties = null_mut();
        check(
            (point.table::<IPointerPoint_Vtbl>().Properties)(point.raw(), &mut properties),
            "Pointer properties",
        )?;
        let properties = Object::owned(properties)?.query(&IID_IPointerPointProperties)?;
        let table = properties.table::<IPointerPointProperties_Vtbl>();
        if kind == EventKind::Wheel {
            let (mut horizontal, mut delta) = (false, 0);
            check(
                (table.IsHorizontalMouseWheel)(properties.raw(), &mut horizontal),
                "Horizontal wheel",
            )?;
            check(
                (table.MouseWheelDelta)(properties.raw(), &mut delta),
                "Wheel delta",
            )?;
            Ok((!horizontal && delta != 0).then_some(Input::VolumeWheel(delta)))
        } else {
            let mut update = PointerUpdateKind::Other;
            check(
                (table.PointerUpdateKind)(properties.raw(), &mut update),
                "Pointer update",
            )?;
            if kind == EventKind::Press && update.0 == PointerUpdateKind::MiddleButtonPressed.0 {
                return Ok(Some(Input::VolumeMute));
            }
            // XAML can omit Tapped for an ordinary mouse click. Pair the
            // actual press and release on this clock. Touch/pen retain their
            // native tap recognition (including cancellation while scrolling).
            let expected = if kind == EventKind::Press {
                PointerUpdateKind::LeftButtonPressed
            } else {
                PointerUpdateKind::LeftButtonReleased
            };
            if !context.options.calendar || update.0 != expected.0 {
                return Ok(None);
            }
            let mut device = null_mut();
            let point_table = point.table::<IPointerPoint_Vtbl>();
            check(
                (point_table.PointerDevice)(point.raw(), &mut device),
                "Pointer device",
            )?;
            let device = Object::owned(device)?.query(&IID_IPointerDevice)?;
            let mut device_type = PointerDeviceType::Touch;
            check(
                (device.table::<IPointerDevice_Vtbl>().PointerDeviceType)(
                    device.raw(),
                    &mut device_type,
                ),
                "Pointer device type",
            )?;
            if device_type.0 != PointerDeviceType::Mouse.0 {
                return Ok(None);
            }
            let mut id = 0;
            check((point_table.PointerId)(point.raw(), &mut id), "Pointer id")?;
            if kind == EventKind::Press {
                CLICKS.with_borrow_mut(|counts| counts.pressed += 1);
                context.gesture.set(Gesture::LeftDown(id));
                // The enclosing IconView can capture the mouse when the press
                // bubbles up. Keep the matching release on this clock even if
                // the pointer moves. XAML ends capture on release or cancel.
                if capture_mouse(&relative, args)? {
                    CLICKS.with_borrow_mut(|counts| counts.captured += 1);
                    check(
                        (args.table::<IPointerRoutedEventArgs_Vtbl>().SetHandled)(args.raw(), true),
                        "Clock mouse press",
                    )?;
                }
                return Ok(None);
            }
            if pressed != Some(id) {
                return Ok(None);
            }
            CLICKS.with_borrow_mut(|counts| counts.released += 1);
            Ok(Some(Input::Pointer))
        }
    }
}
fn capture_mouse(element: &Object, args: &Object) -> Result<bool, String> {
    unsafe {
        let mut pointer = null_mut();
        check(
            (args.table::<IPointerRoutedEventArgs_Vtbl>().Pointer)(args.raw(), &mut pointer),
            "Clock pointer",
        )?;
        if pointer.is_null() {
            return Ok(false);
        }
        let pointer = Object::owned(pointer)?;
        let mut captured = false;
        check(
            (element.table::<IUIElement_Vtbl>().CapturePointer)(
                element.raw(),
                pointer.raw(),
                &mut captured,
            ),
            "Capture clock pointer",
        )?;
        Ok(captured)
    }
}
fn guid_eq(a: GUID, b: GUID) -> bool {
    a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4
}
/// `island` is the verified native HWND whose client origin corresponds to the
/// XamlRoot. Passing the outer taskbar HWND without proving this is incorrect.
pub fn bounds(element: &Object, island: HWND) -> Result<Rect, String> {
    unsafe {
        if GetWindowThreadProcessId(island, null_mut()) != GetCurrentThreadId() {
            return Err("XAML 原生窗口不属于当前线程".into());
        }
        let ui = element.query(&IID_IUIElement)?;
        let fe = element.query(&IID_IFrameworkElement)?;
        let mut width = 0.;
        let mut height = 0.;
        check(
            (fe.table::<IFrameworkElement_Vtbl>().ActualWidth)(fe.raw(), &mut width),
            "ActualWidth",
        )?;
        check(
            (fe.table::<IFrameworkElement_Vtbl>().ActualHeight)(fe.raw(), &mut height),
            "ActualHeight",
        )?;
        let ui10 = element.query(&IID_IUIElement10)?;
        let mut root = null_mut();
        check(
            (ui10.table::<IUIElement10_Vtbl>().XamlRoot)(ui10.raw(), &mut root),
            "XamlRoot",
        )?;
        let root = Object::owned(root)?.query(&IID_IXamlRoot)?;
        let mut scale = 0.;
        check(
            (root.table::<IXamlRoot_Vtbl>().RasterizationScale)(root.raw(), &mut scale),
            "RasterizationScale",
        )?;
        let mut content = null_mut();
        check(
            (root.table::<IXamlRoot_Vtbl>().Content)(root.raw(), &mut content),
            "Content",
        )?;
        let content = Object::owned(content)?.query(&IID_IUIElement)?;
        let mut transform = null_mut();
        check(
            (ui.table::<IUIElement_Vtbl>().TransformToVisual)(
                ui.raw(),
                content.raw(),
                &mut transform,
            ),
            "TransformToVisual",
        )?;
        let transform = Object::owned(transform)?.query(&IID_IGeneralTransform)?;
        let mut rect: crate::xaml_abi::Rect = std::mem::zeroed();
        check(
            (transform.table::<IGeneralTransform_Vtbl>().TransformBounds)(
                transform.raw(),
                crate::xaml_abi::Rect {
                    X: 0.,
                    Y: 0.,
                    Width: width as f32,
                    Height: height as f32,
                },
                &mut rect,
            ),
            "TransformBounds",
        )?;
        let mut origin = POINT { x: 0, y: 0 };
        if ClientToScreen(island, &mut origin) == 0 {
            return Err("无法读取 XAML 屏幕坐标".into());
        }
        physical_bounds(rect, scale, origin)
    }
}
fn physical_bounds(rect: crate::xaml_abi::Rect, scale: f64, origin: POINT) -> Result<Rect, String> {
    if !scale.is_finite()
        || !(0.5..=8.).contains(&scale)
        || ![rect.X, rect.Y, rect.Width, rect.Height]
            .iter()
            .all(|v| v.is_finite())
        || rect.Width <= 0.
        || rect.Height <= 0.
    {
        return Err(format!(
            "XAML 点击几何信息无效：x={}, y={}, width={}, height={}, scale={scale}",
            rect.X, rect.Y, rect.Width, rect.Height
        ));
    }
    let values = [
        origin.x as f64 + rect.X as f64 * scale,
        origin.y as f64 + rect.Y as f64 * scale,
        origin.x as f64 + (rect.X as f64 + rect.Width as f64) * scale,
        origin.y as f64 + (rect.Y as f64 + rect.Height as f64) * scale,
    ];
    if values
        .iter()
        .any(|v| *v < i32::MIN as f64 || *v > i32::MAX as f64)
    {
        return Err("点击坐标溢出".into());
    }
    let bounds = Rect {
        left: values[0].floor() as i32,
        top: values[1].floor() as i32,
        right: values[2].ceil() as i32,
        bottom: values[3].ceil() as i32,
    };
    bounds.validate()?;
    Ok(bounds)
}
pub struct Subscription {
    element: Object,
    context: Rc<Context>,
    tap: Option<i64>,
    key: Option<i64>,
    wheel: Option<i64>,
    press: Option<i64>,
    release: Option<i64>,
    cancel: Option<i64>,
    hit_area: RefCell<crate::input_surface::Surface>,
}
impl Subscription {
    pub fn prepare(
        element: &Object,
        island: HWND,
        owner: Owner,
        clock_id: u64,
        sequence: Rc<Sequence>,
        publish: impl Fn(Activation) -> bool + 'static,
    ) -> Result<Self, String> {
        Self::prepare_with_options(
            element,
            island,
            owner,
            clock_id,
            sequence,
            Options::default(),
            publish,
        )
    }
    pub fn prepare_with_options(
        element: &Object,
        island: HWND,
        owner: Owner,
        clock_id: u64,
        sequence: Rc<Sequence>,
        options: Options,
        publish: impl Fn(Activation) -> bool + 'static,
    ) -> Result<Self, String> {
        owner.validate()?;
        if clock_id == 0
            || unsafe { GetWindowThreadProcessId(island, null_mut()) }
                != unsafe { GetCurrentThreadId() }
        {
            return Err("点击订阅目标无效".into());
        }
        let context = Rc::new(Context {
            thread: unsafe { GetCurrentThreadId() },
            active: Cell::new(false),
            sequence,
            clock_id,
            owner,
            island,
            publish: Box::new(publish),
            options,
            gesture: Cell::new(Gesture::Idle),
        });
        let mut subscription = Self {
            element: element.query(&IID_IUIElement)?,
            context,
            tap: None,
            key: None,
            wheel: None,
            press: None,
            release: None,
            cancel: None,
            hit_area: RefCell::new(crate::input_surface::Surface::prepare(
                element,
                options.calendar,
            )?),
        };
        unsafe {
            let table = subscription.element.table::<IUIElement_Vtbl>();
            let tap = handler(subscription.context.clone(), EventKind::Tap)?;
            let mut token = 0;
            check(
                (table.Tapped)(subscription.element.raw(), tap.raw(), &mut token),
                "Tapped subscription",
            )?;
            subscription.tap = Some(token);
            let key = handler(subscription.context.clone(), EventKind::Key)?;
            check(
                (table.KeyDown)(subscription.element.raw(), key.raw(), &mut token),
                "KeyDown subscription",
            )?;
            subscription.key = Some(token);
            if options.volume_scroll {
                let delegate = handler(subscription.context.clone(), EventKind::Wheel)?;
                check(
                    (table.PointerWheelChanged)(
                        subscription.element.raw(),
                        delegate.raw(),
                        &mut token,
                    ),
                    "Wheel subscription",
                )?;
                subscription.wheel = Some(token);
            }
            for (enabled, kind, subscribe, token_slot) in [
                (
                    options.volume_mute || options.calendar,
                    EventKind::Press,
                    table.PointerPressed,
                    &mut subscription.press,
                ),
                (
                    options.calendar,
                    EventKind::Release,
                    table.PointerReleased,
                    &mut subscription.release,
                ),
                (
                    options.calendar,
                    EventKind::Cancel,
                    table.PointerCanceled,
                    &mut subscription.cancel,
                ),
            ] {
                if enabled {
                    let delegate = handler(subscription.context.clone(), kind)?;
                    check(
                        subscribe(subscription.element.raw(), delegate.raw(), &mut token),
                        "Clock pointer subscription",
                    )?;
                    *token_slot = Some(token);
                }
            }
        }
        Ok(subscription)
    }
    pub fn activate(&self) -> Result<(), String> {
        if self.tap.is_none() || self.key.is_none() {
            return Err("点击订阅已解除或不完整".into());
        }
        self.hit_area.borrow_mut().activate()?;
        self.context.active.set(true);
        Ok(())
    }
    pub fn suspend(&self) {
        self.context.active.set(false);
    }
    pub fn detach(&mut self) -> Result<(), String> {
        self.suspend();
        // Temporary suspension during tray refresh must preserve the in-flight
        // gesture. Only a full detach or the next press ends its lifetime.
        self.context.gesture.set(Gesture::Idle);
        let mut errors = Vec::new();
        unsafe {
            let table = self.element.table::<IUIElement_Vtbl>();
            if let Some(token) = self.tap {
                match check(
                    (table.RemoveTapped)(self.element.raw(), token),
                    "Remove tapped handler",
                ) {
                    Ok(()) => self.tap = None,
                    Err(e) => errors.push(e),
                }
            }
            if let Some(value) = self.key {
                match check(
                    (table.RemoveKeyDown)(self.element.raw(), value),
                    "Remove key handler",
                ) {
                    Ok(()) => self.key = None,
                    Err(e) => errors.push(e),
                }
            }
            for (token, remove, name) in [
                (
                    &mut self.wheel,
                    table.RemovePointerWheelChanged,
                    "Remove wheel handler",
                ),
                (
                    &mut self.press,
                    table.RemovePointerPressed,
                    "Remove press handler",
                ),
                (
                    &mut self.release,
                    table.RemovePointerReleased,
                    "Remove release handler",
                ),
                (
                    &mut self.cancel,
                    table.RemovePointerCanceled,
                    "Remove cancel handler",
                ),
            ] {
                if let Some(value) = *token {
                    match check(remove(self.element.raw(), value), name) {
                        Ok(()) => *token = None,
                        Err(error) => errors.push(error),
                    }
                }
            }
        }
        if let Err(e) = self.hit_area.borrow_mut().restore() {
            errors.push(e);
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }
}

/// Retains the event delegate across teardown for isolated lifecycle checks.
pub(crate) struct Probe {
    handler: Object,
    element: Object,
    args: Object,
}
impl Probe {
    pub fn invoke(&self) -> Result<bool, String> {
        self.invoke_with_handled(false)
    }
    pub fn invoke_with_handled(&self, handled: bool) -> Result<bool, String> {
        unsafe {
            let table = self.args.table::<ITappedRoutedEventArgs_Vtbl>();
            check(
                (table.SetHandled)(self.args.raw(), handled),
                "Reset probe event",
            )?;
            check(
                (self.handler.table::<HandlerTable>().invoke)(
                    self.handler.raw(),
                    self.element.raw(),
                    self.args.raw(),
                ),
                "Invoke retained input delegate",
            )?;
            let mut handled = false;
            check(
                (table.Handled)(self.args.raw(), &mut handled),
                "Read probe event",
            )?;
            Ok(handled)
        }
    }
}
impl Subscription {
    pub(crate) fn probe(&self) -> Result<Probe, String> {
        Ok(Probe {
            handler: handler(self.context.clone(), EventKind::Tap)?,
            element: self.element.query(&IID_IUIElement)?,
            args: crate::preview::activate("Windows.UI.Xaml.Input.TappedRoutedEventArgs")?
                .query(&IID_ITappedRoutedEventArgs)?,
        })
    }
}
impl Drop for Subscription {
    fn drop(&mut self) {
        if self.detach().is_err() {
            // A native object may retain our delegate after failed removal.
            // Keep its executable code mapped until process exit; the context
            // is already inactive and cannot publish any more events.
            unsafe {
                use windows_sys::Win32::System::LibraryLoader::*;
                let mut module = null_mut();
                GetModuleHandleExW(
                    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
                    invoke as *const u16,
                    &mut module,
                );
            }
        }
    }
}

/// Real XAML subscription lifetime and WinRT event-argument checks. This
/// deliberately invokes the delegate; actual OS input is verified in the UI.
pub(crate) fn self_test(
    element: &Object,
    island: HWND,
    owner: Owner,
) -> Result<Vec<&'static str>, String> {
    use std::cell::RefCell;
    let baseline = LIVE_HANDLERS.load(Ordering::Relaxed);
    let events = Rc::new(RefCell::new(Vec::new()));
    let collected = events.clone();
    let mut subscription = Subscription::prepare(
        element,
        island,
        owner.clone(),
        1,
        Sequence::new(),
        move |event| {
            collected.borrow_mut().push(event);
            true
        },
    )?;
    subscription.activate()?;
    let tap = handler(subscription.context.clone(), EventKind::Tap)?;
    let args = crate::preview::activate("Windows.UI.Xaml.Input.TappedRoutedEventArgs")?
        .query(&IID_ITappedRoutedEventArgs)?;
    unsafe {
        check(
            (tap.table::<HandlerTable>().invoke)(tap.raw(), element.raw(), args.raw()),
            "Invoke tapped check",
        )?;
        let mut handled = false;
        check(
            (args.table::<ITappedRoutedEventArgs_Vtbl>().Handled)(args.raw(), &mut handled),
            "Handled check",
        )?;
        if !handled || events.borrow().len() != 1 {
            return Err("原生点击委托未发布或标记事件".into());
        }
        let event = events.borrow()[0].clone();
        if event.anchor != bounds(element, island)? || event.input != Input::Pointer {
            return Err("原生点击坐标不匹配".into());
        }
        subscription.detach()?;
        check(
            (args.table::<ITappedRoutedEventArgs_Vtbl>().SetHandled)(args.raw(), false),
            "Reset test args",
        )?;
        check(
            (tap.table::<HandlerTable>().invoke)(tap.raw(), element.raw(), args.raw()),
            "Invoke detached check",
        )?;
        if events.borrow().len() != 1 {
            return Err("已解除点击订阅仍发布事件".into());
        }
    }
    drop(tap);
    drop(subscription);
    // The receiver can accept a message whose synchronous reply times out.
    let gate = RefCell::new(litetray_adapter_protocol::activation::Gate::new(
        owner.clone(),
        vec![(1, island as u64)],
    )?);
    let mut rejected = Subscription::prepare(
        element,
        island,
        owner.clone(),
        1,
        Sequence::new(),
        move |event| {
            let bytes = serde_json::to_vec(&event).unwrap();
            gate.borrow_mut().accept(&bytes).is_ok() && event.sequence > 1
        },
    )?;
    rejected.activate()?;
    let tap = handler(rejected.context.clone(), EventKind::Tap)?;
    unsafe {
        check(
            (args.table::<ITappedRoutedEventArgs_Vtbl>().SetHandled)(args.raw(), false),
            "Reset rejected event",
        )?;
        check(
            (tap.table::<HandlerTable>().invoke)(tap.raw(), element.raw(), args.raw()),
            "Invoke rejected event",
        )?;
        let mut handled = false;
        check(
            (args.table::<ITappedRoutedEventArgs_Vtbl>().Handled)(args.raw(), &mut handled),
            "Rejected Handled",
        )?;
        if handled {
            return Err("发布失败不应吞掉输入".into());
        }
        if !rejected.probe()?.invoke()? {
            return Err("回执超时后，下一次时钟单击被当成重复消息".into());
        }
    }
    rejected.detach()?;
    drop(tap);
    drop(rejected);
    for _ in 0..12 {
        let mut sub =
            Subscription::prepare(element, island, owner.clone(), 1, Sequence::new(), |_| {
                false
            })?;
        sub.activate()?;
        sub.detach()?;
    }
    // Exercise the real XAML add/remove slots and delegate interface queries
    // for both volume controls, while preserving the native calendar choice.
    for calendar in [false, true] {
        let options = Options {
            calendar,
            volume_scroll: true,
            volume_mute: true,
        };
        let mut sub = Subscription::prepare_with_options(
            element,
            island,
            owner.clone(),
            1,
            Sequence::new(),
            options,
            |_| true,
        )?;
        let probe = sub.probe()?;
        if probe.invoke()? {
            return Err("准备阶段不能消费输入".into());
        }
        sub.activate()?;
        if sub.wheel.is_none()
            || sub.press.is_none()
            || sub.release.is_some() != calendar
            || sub.cancel.is_some() != calendar
            || probe.invoke()? != calendar
        {
            return Err("音量订阅未生效或影响系统日历选项".into());
        }
        for kind in [
            EventKind::Wheel,
            EventKind::Press,
            EventKind::Release,
            EventKind::Cancel,
        ] {
            handler(sub.context.clone(), kind)?.query(&IID_POINTER)?;
        }
        sub.detach()?;
        if sub.wheel.is_some()
            || sub.press.is_some()
            || sub.release.is_some()
            || sub.cancel.is_some()
            || probe.invoke()?
        {
            return Err("音量订阅未完全解除".into());
        }
    }
    pointer_checks::run(element, island, owner)?;
    if LIVE_HANDLERS.load(Ordering::Relaxed) != baseline {
        return Err("点击委托引用未释放".into());
    }
    Ok(vec![
        "xaml_input_delegate_activation_bounds",
        "xaml_input_detach_suppresses_callback",
        "xaml_input_repeated_subscription_cleanup",
        "xaml_input_rejected_delivery_preserves_default",
        "xaml_input_lost_ack_does_not_block_next_click",
        "xaml_volume_subscriptions_respect_system_calendar",
        "xaml_volume_delegates_release_on_stop",
        "xaml_middle_gesture_does_not_open_calendar",
        "xaml_mouse_release_toggles_once_with_or_without_tapped",
        "xaml_cancelled_mouse_and_outside_release_ignore_late_tap",
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounds_keep_negative_coordinates_and_round_outwards() {
        let r = physical_bounds(
            crate::xaml_abi::Rect {
                X: 10.5,
                Y: 2.,
                Width: 101.,
                Height: 30.,
            },
            1.25,
            POINT { x: -1920, y: -60 },
        )
        .unwrap();
        assert_eq!(
            r,
            Rect {
                left: -1907,
                top: -58,
                right: -1780,
                bottom: -20
            }
        );
        assert!(
            physical_bounds(
                crate::xaml_abi::Rect {
                    X: 0.,
                    Y: 0.,
                    Width: f32::NAN,
                    Height: 30.
                },
                1.,
                POINT { x: 0, y: 0 }
            )
            .is_err()
        );
    }
}
