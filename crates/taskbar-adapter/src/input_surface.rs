//! A transparent fill makes the passive clock layout receive padded clicks
//! before they bubble to IconView. No new controls, layout or shell hooks.
use crate::{
    property::{Property, property},
    xaml::{Object, check, factory},
    xaml_abi::*,
};

pub(crate) struct Surface {
    changes: Vec<(Property, Object)>,
}
impl Surface {
    pub(crate) fn prepare(element: &Object, calendar: bool) -> Result<Self, String> {
        let mut changes = Vec::new();
        if element.try_query(&IID_IPanel)?.is_some() {
            let statics = factory("Windows.UI.Xaml.Controls.Panel", &IID_IPanelStatics)?;
            let background = unsafe {
                property(
                    &statics,
                    statics.table::<IPanelStatics_Vtbl>().BackgroundProperty,
                )?
            };
            if crate::tray::read(element, &background)?.is_none() {
                changes.push((
                    Property::capture(element, background)?,
                    crate::preview::activate("Windows.UI.Xaml.Media.SolidColorBrush")?,
                ));
            }
        }
        // XAML can turn the second Tapped into DoubleTapped. Only the custom
        // calendar needs both releases delivered as individual taps.
        if calendar {
            let statics = factory("Windows.UI.Xaml.UIElement", &IID_IUIElementStatics)?;
            let values = factory(
                "Windows.Foundation.PropertyValue",
                &IID_IPropertyValueStatics,
            )?;
            unsafe {
                let double_tap = property(
                    &statics,
                    statics
                        .table::<IUIElementStatics_Vtbl>()
                        .IsDoubleTapEnabledProperty,
                )?;
                let mut disabled = std::ptr::null_mut();
                check(
                    (values.table::<IPropertyValueStatics_Vtbl>().CreateBoolean)(
                        values.raw(),
                        false,
                        &mut disabled,
                    ),
                    "PropertyValue.CreateBoolean",
                )?;
                let disabled = Object::owned(disabled)?;
                changes.push((Property::capture(element, double_tap)?, disabled));
            }
        }
        Ok(Self { changes })
    }
    pub(crate) fn activate(&mut self) -> Result<(), String> {
        for (property, value) in &mut self.changes {
            property.set(value)?;
        }
        Ok(())
    }
    pub(crate) fn restore(&mut self) -> Result<(), String> {
        let mut result = Ok(());
        for (property, _) in self.changes.iter_mut().rev() {
            result = result.and(property.restore());
        }
        result
    }
}

pub(crate) fn self_test(
    owner: litetray_adapter_protocol::clock::Owner,
    frame: litetray_adapter_protocol::clock::Frame,
) -> Result<Vec<&'static str>, String> {
    use crate::{
        input::{Sequence, Subscription},
        preview::ModelFixture,
    };
    use std::{cell::Cell, rc::Rc};
    let fixture = ModelFixture::new(
        owner.clone(),
        frame,
        r#"<Grid xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml"><Grid x:Name="Clock" Width="160" Height="64"><StackPanel VerticalAlignment="Center" HorizontalAlignment="Center"><TextBlock Text="12:34"/><TextBlock Text="2026/11/07"/></StackPanel></Grid></Grid>"#,
    )?;
    let input = fixture.input("Clock", 1)?;
    let double_tap_enabled = || unsafe {
        let element = input.element.query(&IID_IUIElement)?;
        let mut enabled = false;
        check(
            (element.table::<IUIElement_Vtbl>().IsDoubleTapEnabled)(element.raw(), &mut enabled),
            "Clock double-tap setting",
        )?;
        Ok::<_, String>(enabled)
    };
    let original_double_tap = double_tap_enabled()?;
    let statics = factory("Windows.UI.Xaml.Controls.Panel", &IID_IPanelStatics)?;
    let background = unsafe {
        property(
            &statics,
            statics.table::<IPanelStatics_Vtbl>().BackgroundProperty,
        )?
    };
    let read = || crate::tray::read(&input.element, &background);
    let events = Rc::new(Cell::new(0));
    let seen = events.clone();
    let mut sub = Subscription::prepare(
        &input.element,
        input.island,
        owner,
        1,
        Sequence::new(),
        move |_| {
            seen.set(seen.get() + 1);
            true
        },
    )?;
    if read()?.is_some() {
        return Err("准备点击接管不应改写背景".into());
    }
    sub.activate()?;
    if double_tap_enabled()? {
        return Err("自定义日历的第二次点击仍可能被识别为 DoubleTapped".into());
    }
    let brush = read()?
        .ok_or("完整点击区域缺少透明背景")?
        .query(&IID_ISolidColorBrush)?;
    let mut color: Color = unsafe { std::mem::zeroed() };
    unsafe {
        check(
            (brush.table::<ISolidColorBrush_Vtbl>().Color)(brush.raw(), &mut color),
            "Clock input brush",
        )?;
    }
    let probe = sub.probe()?;
    let handled = probe.invoke()?;
    let native_actions = usize::from(!handled);
    if color.A != 0 || events.get() != 1 || native_actions != 0 {
        return Err("透明内容区应先处理点击，阻止祖先日历动作".into());
    }
    probe.invoke_with_handled(true)?;
    if events.get() != 1 {
        return Err("已处理事件不应再次打开日历".into());
    }
    sub.detach()?;
    if read()?.is_some() || probe.invoke()? || double_tap_enabled()? != original_double_tap {
        return Err("退出后未恢复原始背景和系统点击".into());
    }
    Ok(vec![
        "clock_double_tap_setting_restores_after_custom_calendar",
        "clock_passive_hit_surface_is_transparent",
        "clock_input_surface_restores_background",
        "clock_handled_event_never_opens_second_calendar",
    ])
}
