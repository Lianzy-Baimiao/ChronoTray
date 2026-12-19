//! Simulate native clock refreshes using real XAML setters and bindings.
//! No Explorer access or process hook is used by these checks.
use crate::{
    clock::{ClockLease, boxed_text, load},
    xaml::{Object, StringHandle, check},
    xaml_abi::*,
};
use windows_core::Interface;

fn measured_height(node: &Object) -> Result<f32, String> {
    let element = node.query(&IID_IUIElement)?;
    let available = Size {
        Width: 600.,
        Height: 200.,
    };
    let mut desired = Size {
        Width: 0.,
        Height: 0.,
    };
    unsafe {
        let table = element.table::<IUIElement_Vtbl>();
        check((table.Measure)(element.raw(), available), "Measure clock")?;
        check(
            (table.DesiredSize)(element.raw(), &mut desired),
            "Clock desired size",
        )?;
    }
    Ok(desired.Height)
}

pub(crate) fn check_runs(node: &Object, expected: &[(&str, f64, [u8; 4])]) -> Result<(), String> {
    let items = crate::clock_inlines::collection(node)?;
    let count = items.Size().map_err(|e| e.to_string())?;
    require(
        count as usize == expected.len(),
        &format!("expected {} runs, got {count}", expected.len()),
    )?;
    for (i, (content, size, rgba)) in expected.iter().enumerate() {
        let item = items.GetAt(i as u32).map_err(|e| e.to_string())?;
        unsafe {
            let run = Object::query_borrowed(item.as_raw(), &IID_IRun)?;
            let text = run.string(run.table::<IRun_Vtbl>().Text, 8192)?;
            let element = run.query(&IID_ITextElement)?;
            let table = element.table::<ITextElement_Vtbl>();
            let mut actual_size = 0.;
            check(
                (table.FontSize)(element.raw(), &mut actual_size),
                "Run.FontSize",
            )?;
            let brush = crate::property::property(&element, table.Foreground)?
                .query(&IID_ISolidColorBrush)?;
            let mut color: Color = std::mem::zeroed();
            check(
                (brush.table::<ISolidColorBrush_Vtbl>().Color)(brush.raw(), &mut color),
                "Run color",
            )?;
            require(
                text == *content
                    && actual_size == *size
                    && [color.R, color.G, color.B, color.A] == *rgba,
                &format!("run {i} text, size or foreground"),
            )?;
        }
    }
    Ok(())
}
fn text(node: &Object) -> Result<String, String> {
    let node = node.query(&IID_ITextBlock)?;
    unsafe { node.string(node.table::<ITextBlock_Vtbl>().Text, 4096) }
}
fn require(value: bool, label: &str) -> Result<(), String> {
    if value {
        Ok(())
    } else {
        Err(format!("原生时钟刷新检查失败：{label}"))
    }
}
pub(crate) fn run() -> Result<Vec<&'static str>, String> {
    compact_display()?;
    let baseline = crate::clock_text::TextLayer::handler_count();
    let time = load(
        r#"<TextBlock xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" Text="System time"/>"#,
    )?;
    let date = load(
        r#"<TextBlock xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" Text="{Binding}" DataContext="System date"/>"#,
    )?;
    let container =
        load(r#"<Grid xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"/>"#)?;
    let mut lease = ClockLease::capture_native(&time, &date, &container)?;
    require(
        text(&time)? == "System time" && text(&date)? == "System date",
        "prepare leaves originals visible",
    )?;
    lease.apply("12:34:56", "多云 24°C", 12., "Segoe UI", 240.)?;
    require(
        text(&time)? == "12:34:56" && text(&date)? == "多云 24°C",
        "initial custom frame",
    )?;
    let tb = time.query(&IID_ITextBlock)?;
    let fe = date.query(&IID_IFrameworkElement)?;
    for n in 0..120 {
        unsafe {
            let value = StringHandle::new(&format!("System time {n}"))?;
            check(
                (tb.table::<ITextBlock_Vtbl>().SetText)(tb.raw(), value.0),
                "simulate native time refresh",
            )?;
            check(
                (fe.table::<IFrameworkElement_Vtbl>().SetDataContext)(
                    fe.raw(),
                    boxed_text(&format!("System date {n}"))?.raw(),
                ),
                "simulate native date binding refresh",
            )?;
        }
        require(
            text(&time)? == "12:34:56" && text(&date)? == "多云 24°C",
            &format!(
                "system refresh cannot overwrite displayed custom text at {n}: {:?} / {:?}",
                text(&time)?,
                text(&date)?
            ),
        )?;
    }
    lease.tick("12:35:00", "雨 23°C")?;
    require(
        text(&time)? == "12:35:00" && text(&date)? == "雨 23°C",
        "custom tick after native refresh",
    )?;
    lease.restore()?;
    require(
        text(&time)? == "System time 119" && text(&date)? == "System date 119" && lease.clean(),
        "stop reveals latest native values and live binding",
    )?;
    lease.restore()?;
    unsafe {
        check(
            (fe.table::<IFrameworkElement_Vtbl>().SetDataContext)(
                fe.raw(),
                boxed_text("After stop")?.raw(),
            ),
            "binding after stop",
        )?;
    }
    require(
        text(&date)? == "After stop",
        "binding survives repeated stop",
    )?;
    {
        let mut again = ClockLease::capture_native(&time, &date, &container)?;
        again.apply(
            "Second session",
            "Second session date",
            13.,
            "Segoe UI",
            260.,
        )?;
    }
    require(
        text(&time)? == "System time 119" && text(&date)? == "After stop",
        "drop restores native base values",
    )?;
    drop(lease);
    require(
        crate::clock_text::TextLayer::handler_count() == baseline,
        "all refresh callbacks released",
    )?;
    Ok(vec![
        "native_clock_refresh_text_priority",
        "native_clock_refresh_binding_priority",
        "native_clock_stop_reveals_latest_values",
        "native_clock_drop_releases_text_override",
        "compact_clock_initial_display_and_live_size_switches",
        "compact_clock_preserves_native_visibility_and_restore",
        "compact_clock_optional_two_lines_and_live_preference_changes",
        "compact_clock_independent_colors_and_sizes_across_refresh_and_resize",
        "compact_clock_style_only_changes_empty_lines_and_literal_text",
    ])
}

fn compact_display() -> Result<(), String> {
    let baseline = crate::clock_text::TextLayer::handler_count();
    let time = load(
        r#"<TextBlock xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" Text="System time"/>"#,
    )?;
    let date = load(
        r#"<TextBlock xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" Visibility="Collapsed" Text="System date"/>"#,
    )?;
    let container =
        load(r#"<StackPanel xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"/>"#)?;
    let mut lease = ClockLease::capture_native(&time, &date, &container)?;
    lease.apply("12:34", "晴 24°C", 12., "Segoe UI", 0.)?;
    require(
        text(&time)? == "12:34 · 晴 24°C",
        "compact cold start keeps both configured lines",
    )?;
    let element = date.query(&IID_IUIElement)?;
    let time_text = time.query(&IID_ITextBlock)?;
    for n in 0..20 {
        let collapsed = n % 2 == 1;
        unsafe {
            check(
                (element.table::<IUIElement_Vtbl>().SetVisibility)(
                    element.raw(),
                    Visibility(i32::from(collapsed)),
                ),
                "simulate taskbar size change",
            )?;
        }
        // The content is unchanged: a size switch must bypass text caching.
        lease.tick("12:34", "晴 24°C")?;
        let expected = if collapsed {
            "12:34 · 晴 24°C"
        } else {
            "12:34"
        };
        require(
            text(&time)? == expected,
            "live taskbar size changes retain custom content",
        )?;
        unsafe {
            let native = StringHandle::new("Latest native time")?;
            check(
                (time_text.table::<ITextBlock_Vtbl>().SetText)(time_text.raw(), native.0),
                "native refresh in compact mode",
            )?;
        }
        require(
            text(&time)? == expected,
            "Shell refresh cannot hide compact custom content",
        )?;
        require(
            crate::xaml::visibility(&date)? == Some(!collapsed),
            "respect Shell's date visibility",
        )?;
    }
    let mut frame: litetray_adapter_protocol::clock::Frame = serde_json::from_value(serde_json::json!({
        "text": {"top": "12:34", "bottom": "晴 24°C"},
        "style": {"font_family": "Segoe UI", "font_size": 12, "width": 0, "compact_two_lines": true,
                  "top_color": "#FF8000", "bottom_color": "#00FFFF", "bottom_style": {"font_size": 17}}
    })).map_err(|e| e.to_string())?;
    lease.update(&frame, true)?;
    require(
        text(&time)? == "12:34\n晴 24°C",
        "explicit compact two-line display",
    )?;
    let expected = [
        ("12:34\n", 12., [255, 128, 0, 255]),
        ("晴 24°C", 17., [0, 255, 255, 255]),
    ];
    check_runs(&time, &expected)?;
    unsafe {
        let native = StringHandle::new("Latest native time")?;
        check(
            (time_text.table::<ITextBlock_Vtbl>().SetText)(time_text.raw(), native.0),
            "native refresh with forced two lines",
        )?;
        check_runs(&time, &expected)?;
        check(
            (element.table::<IUIElement_Vtbl>().SetVisibility)(element.raw(), Visibility(0)),
            "return to regular taskbar",
        )?;
    }
    lease.update(&frame, false)?;
    require(
        text(&time)? == "12:34" && text(&date)? == "晴 24°C",
        "two-line option does not duplicate rows on regular taskbars",
    )?;
    unsafe {
        check(
            (element.table::<IUIElement_Vtbl>().SetVisibility)(element.raw(), Visibility(1)),
            "return to compact taskbar",
        )?;
    }
    lease.update(&frame, false)?;
    require(
        text(&time)? == "12:34\n晴 24°C",
        "two-line preference survives size change",
    )?;
    check_runs(&time, &expected)?;
    // Vary only one style dimension at a time, without changing the text.
    let height = measured_height(&time)?;
    frame.style.bottom_style.font_size = None;
    lease.update(&frame, true)?;
    check_runs(&time, &[expected[0], ("晴 24°C", 12., [0, 255, 255, 255])])?;
    require(
        measured_height(&time)? < height,
        "smaller second line reduces native text height",
    )?;
    frame.style.bottom_color = frame.style.top_color.clone();
    lease.update(&frame, true)?;
    check_runs(&time, &[("12:34\n晴 24°C", 12., [255, 128, 0, 255])])?;
    frame.style.bottom_style.font_size = Some(10);
    lease.update(&frame, true)?;
    check_runs(&time, &[expected[0], ("晴 24°C", 10., [255, 128, 0, 255])])?;
    frame.style.bottom_style.font_size = Some(17);
    frame.style.bottom_color = Some("#00FFFF".into());
    frame.style.compact_two_lines = false;
    lease.update(&frame, true)?;
    require(
        text(&time)? == "12:34 · 晴 24°C",
        "switch back to single line without restarting",
    )?;
    check_runs(&time, &[("12:34 · ", 12., [255, 128, 0, 255]), expected[1]])?;
    lease.tick("", "晴 25°C")?;
    require(text(&time)? == "晴 25°C", "compact bottom-only format")?;
    check_runs(&time, &[("晴 25°C", 17., [0, 255, 255, 255])])?;
    lease.tick("", "")?;
    require(text(&time)?.is_empty(), "empty clock hides both runs")?;
    lease.tick(" 晴\n天 ", " <雨 & 雪> ")?;
    check_runs(
        &time,
        &[
            ("晴 天 · ", 12., [255, 128, 0, 255]),
            ("<雨 & 雪>", 17., [0, 255, 255, 255]),
        ],
    )?;
    lease.restore()?;
    require(
        text(&time)? == "Latest native time" && crate::xaml::visibility(&date)? == Some(false),
        "restore compact native clock",
    )?;
    drop(lease);
    require(
        crate::clock_text::TextLayer::handler_count() == baseline,
        "compact callbacks released",
    )
}
