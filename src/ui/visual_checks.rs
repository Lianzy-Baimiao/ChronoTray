//! Real native controls rendered to a memory DC. This creates only hidden
//! owned windows; it has no Explorer connection, profile, tray icon or network.
use super::*;
use chrono::Datelike;
use chrono::Days;

#[test]
fn weather_icons_have_smooth_edges_and_solid_strokes_at_actual_sizes() {
    on_isolated_desktop(|| unsafe {
        let mut failures = vec![];
        for dpi in [96, 120, 144, 192] {
            for logical in [22, 44] {
                let size = (logical * dpi + 48) / 96;
                let extent = size + 8;
                let dc = CreateCompatibleDC(null_mut());
                let mut info: BITMAPINFO = std::mem::zeroed();
                info.bmiHeader = BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: extent,
                    biHeight: -extent,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..std::mem::zeroed()
                };
                let mut bits = null_mut();
                let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
                assert!(!bitmap.is_null());
                let old = SelectObject(dc, bitmap);
                for (name, description) in [
                    ("sun", "晴"),
                    ("partly-cloudy", "晴间多云"),
                    ("cloud", "阴"),
                    ("rain", "小雨"),
                    ("thunder", "雷阵雨"),
                    ("snow", "雪"),
                    ("sleet", "雨夹雪"),
                    ("fog", "雾"),
                    ("hail", "冰雹"),
                    ("unknown", "未知"),
                ] {
                    for dark in [false, true] {
                        let (bg, fg) = if dark { (30, 240) } else { (250, 30) };
                        design::fill(dc, design::rect(0, 0, extent, extent), rgb(bg, bg, bg));
                        dashboard::weather_icon(
                            dc,
                            design::rect(4, 4, size, size),
                            rgb(fg, fg, fg),
                            description,
                        );
                        GdiFlush();
                        let pixels = std::slice::from_raw_parts(
                            bits.cast::<u8>(),
                            (extent * extent * 4) as usize,
                        );
                        let mut mixed = 0;
                        let mut solid = 0;
                        let mut spill = 0;
                        for (i, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
                            assert!(
                                pixel[0] == pixel[1] && pixel[1] == pixel[2],
                                "colored antialias fringe"
                            );
                            if pixel[0] != bg as u8 {
                                let (x, y) = (i as i32 % extent, i as i32 / extent);
                                if x < 4 || x >= size + 4 || y < 4 || y >= size + 4 {
                                    spill += 1;
                                }
                                if pixel[0].abs_diff(fg as u8) <= 2 {
                                    solid += 1;
                                } else {
                                    mixed += 1;
                                }
                            }
                        }
                        if mixed < 8 || solid < 8 || spill != 0 {
                            failures.push(format!("{description} {logical}px {dpi}dpi dark={dark}: antialiased={mixed}, solid={solid}, outside={spill}"));
                        }
                        if let Some(dir) = std::env::var_os("LITETRAY_WEATHER_ICON_RENDER_DIR") {
                            let dir = std::path::PathBuf::from(dir);
                            std::fs::create_dir_all(&dir).unwrap();
                            let mut bytes = Vec::with_capacity(54 + pixels.len());
                            bytes.extend_from_slice(b"BM");
                            bytes.extend_from_slice(&(54u32 + pixels.len() as u32).to_le_bytes());
                            bytes.extend_from_slice(&[0; 4]);
                            bytes.extend_from_slice(&54u32.to_le_bytes());
                            bytes.extend_from_slice(&40u32.to_le_bytes());
                            bytes.extend_from_slice(&extent.to_le_bytes());
                            bytes.extend_from_slice(&(-extent).to_le_bytes());
                            bytes.extend_from_slice(&1u16.to_le_bytes());
                            bytes.extend_from_slice(&32u16.to_le_bytes());
                            bytes.extend_from_slice(&[0; 24]);
                            bytes.extend_from_slice(pixels);
                            std::fs::write(
                                dir.join(format!(
                                    "{name}-{logical}-{dpi}-{}.bmp",
                                    if dark { "dark" } else { "light" }
                                )),
                                bytes,
                            )
                            .unwrap();
                        }
                    }
                }
                SelectObject(dc, old);
                DeleteObject(bitmap);
                DeleteDC(dc);
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    });
}

#[test]
fn ui_text_has_neutral_antialiased_edges_at_monitor_scales() {
    on_isolated_desktop(|| unsafe {
        // Exercise the same font and drawing path as the calendar. Subpixel
        // RGB fringes are especially visible on its small Chinese labels and
        // do not remain neutral across different monitor pixel arrangements.
        let dc = CreateCompatibleDC(null_mut());
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: 720,
            biHeight: -64,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let mut bits = null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        assert!(!bitmap.is_null());
        let old = SelectObject(dc, bitmap);
        let face = design::font_face();
        let mut failures = vec![];
        let mut antialiased = 0;
        for dpi in [96, 120, 144, 192] {
            for size in [12, 14, 19] {
                for dark in [false, true] {
                    let (background, foreground) = if dark { (32, 255) } else { (255, 26) };
                    let color = |v| rgb(v, v, v);
                    let bounds = RECT {
                        left: 0,
                        top: 0,
                        right: 720,
                        bottom: 64,
                    };
                    design::fill(dc, bounds, color(background));
                    let font = make_font((size * dpi + 48) / 96, 400, &face);
                    design::text(
                        dc,
                        "星期六 · 立冬  农历九月廿九  天气 75%  12:34",
                        bounds,
                        font,
                        color(foreground),
                        DT_SINGLELINE | DT_VCENTER,
                    );
                    GdiFlush();
                    let pixels = std::slice::from_raw_parts(bits.cast::<u8>(), 720 * 64 * 4);
                    let mut fringe = 0;
                    let mut ink = 0;
                    for pixel in pixels.as_chunks::<4>().0 {
                        if pixel[0] != pixel[1] || pixel[1] != pixel[2] {
                            fringe += 1;
                        }
                        if pixel[0] != background as u8 {
                            ink += 1;
                            if pixel[0] != foreground as u8 {
                                antialiased += 1;
                            }
                        }
                    }
                    if fringe != 0 || ink == 0 {
                        failures.push(format!("{dpi} DPI, {size}px, dark={dark}: {fringe} colored edges, {ink} ink pixels"));
                    }
                    DeleteObject(font);
                }
            }
        }
        SelectObject(dc, old);
        DeleteObject(bitmap);
        DeleteDC(dc);
        let mut smoothing = 0i32;
        if SystemParametersInfoW(SPI_GETFONTSMOOTHING, 0, &mut smoothing as *mut _ as _, 0) != 0
            && smoothing != 0
        {
            assert!(antialiased > 0, "text smoothing must not be disabled");
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
        eprintln!("24 text samples: neutral edges at 100/125/150/200%, smoothing retained");
    });
}

#[test]
#[ignore = "uses live public events and an isolated cache"]
fn live_history_follows_visible_clock_panel_across_months() {
    on_isolated_desktop(|| unsafe {
        let dir =
            std::env::temp_dir().join(format!("litetray-calendar-history-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        std::env::set_var("LITETRAY_DATA_DIR", &dir);
        let mut app = app_for_check(true, 120, &dir.join("agenda.json"));
        app.prewarm_panels();
        app.request_history();
        assert!(!dir.join("history").exists());
        let anchor = popup::Rect {
            left: 500,
            top: 700,
            right: 580,
            bottom: 740,
        };
        app.show_panel_at(anchor, PanelOrigin::TaskbarClock);
        let panel = app.panel;
        let view = GetDlgItem(panel, dashboard::ID as i32);
        let hwnd = app.hwnd;
        let catalog = app.history.clone();
        STATE.with(|s| *s.borrow_mut() = Some(app));
        let mut msg = MSG::default();
        for offset in [0, 1] {
            if offset == 1 {
                SendMessageW(GetDlgItem(view, 1101), BM_CLICK, 0, 0);
            }
            let day = dashboard::selection(view).unwrap().selected;
            let deadline = Instant::now() + Duration::from_secs(15);
            while Instant::now() < deadline && catalog.borrow().entries(day).is_none() {
                for event in [history::REQUEST, WM_RESULT] {
                    while PeekMessageW(&mut msg, hwnd, event, event, PM_REMOVE) != 0 {
                        DispatchMessageW(&msg);
                    }
                }
                thread::sleep(Duration::from_millis(10));
            }
            assert!(
                catalog
                    .borrow()
                    .entries(day)
                    .is_some_and(|entries| !entries.is_empty()),
                "{day}"
            );
            assert!(
                dir.join("history")
                    .join(day.format("%m.json").to_string())
                    .is_file()
            );
        }
        let mut app = STATE.with(|s| s.borrow_mut().take().unwrap());
        app.close_panel();
        DestroyWindow(hwnd);
        app.release_resources();
        std::fs::remove_dir_all(dir).unwrap();
    });
}

#[test]
fn module_drag_moves_the_whole_row_and_cancels_without_mutating_the_draft() {
    on_isolated_desktop(|| unsafe {
        for dpi in [96, 120, 144, 192] {
            let path = std::env::temp_dir().join("litetray-module-drag-unused.json");
            let mut app = app_for_check(true, dpi, &path);
            app.page = settings::PANEL;
            app.render();
            let handles = [0, 1, 2, 3, 4, 5].map(|i| app.field(panel_settings::GRIP + i));
            let canvas = app.field(appearance_settings::PREVIEW);
            let original = app.draft.interface.panel_content;
            STATE.with(|s| *s.borrow_mut() = Some(app));
            let mut bounds = RECT::default();
            GetClientRect(canvas, &mut bounds);
            let redraw = || {
                let dc = GetDC(canvas);
                let buffer = design::PaintBuffer::new(dc, bounds).unwrap();
                SendMessageW(
                    canvas,
                    WM_PRINTCLIENT,
                    buffer.dc as usize,
                    PRF_CLIENT as isize,
                );
                drop(buffer);
                ReleaseDC(canvas, dc);
            };
            redraw();
            for (column, row) in [(1, 0), (3, 1)] {
                let point = ((bounds.bottom / 3) << 16) | (column * bounds.right / 4);
                SendMessageW(canvas, WM_MOUSEMOVE, 0, point as isize);
                assert!(
                    panel_settings::highlighted(panel_settings::CHECK + row),
                    "dpi={dpi} row={row}"
                );
            }
            SendMessageW(canvas, WM_MOUSELEAVE, 0, 0);
            assert!(!panel_settings::highlighted(panel_settings::CHECK + 1));
            let draft =
                || STATE.with(|s| s.borrow().as_ref().unwrap().draft.interface.panel_content);
            let calendar = (((bounds.bottom / 3) << 16) | (bounds.right / 4)) as isize;
            let weather = (((bounds.bottom / 3) << 16) | (bounds.right * 3 / 4)) as isize;
            let start = |from, to| {
                SendMessageW(canvas, WM_LBUTTONDOWN, 1, from);
                assert_eq!(GetCapture(), canvas);
                SendMessageW(canvas, WM_MOUSEMOVE, 1, to);
                redraw();
            };
            start(calendar, weather);
            assert_eq!(draft(), original);
            SendMessageW(canvas, WM_KEYDOWN, VK_ESCAPE as usize, 0);
            SendMessageW(canvas, WM_LBUTTONUP, 0, weather);
            assert_ne!(GetCapture(), canvas);
            assert_eq!(draft(), original);
            start(calendar, weather);
            SendMessageW(canvas, WM_LBUTTONUP, 0, -1);
            assert_eq!(draft(), original);
            start(calendar, weather);
            SendMessageW(canvas, WM_LBUTTONUP, 0, weather);
            let mut swapped = original;
            swapped.0.swap(0, 1);
            assert_eq!(draft(), swapped);
            redraw();
            start(weather, calendar);
            SendMessageW(canvas, WM_LBUTTONUP, 0, calendar);
            assert_eq!(draft(), original);
            assert!(STATE.with(|s| s.borrow().as_ref().unwrap().panel.is_null()));
            let drag = |from: usize, to: usize, cancel: bool, outside: bool| {
                let grip = handles[from];
                let mut box_ = RECT::default();
                GetClientRect(handles[to], &mut box_);
                let mut pt = POINT {
                    x: box_.right / 2,
                    y: box_.bottom / 2,
                };
                MapWindowPoints(handles[to], grip, &mut pt, 1);
                let target = ((pt.y as u16 as isize) << 16)
                    | if outside { 4096 } else { pt.x as u16 as isize };
                let before = draft();
                SendMessageW(grip, WM_LBUTTONDOWN, 1, 0);
                assert_eq!(GetCapture(), grip);
                SendMessageW(grip, WM_MOUSEMOVE, 1, target);
                assert_eq!(draft(), before);
                if cancel {
                    SendMessageW(grip, WM_KEYDOWN, VK_ESCAPE as usize, 0);
                }
                SendMessageW(grip, WM_LBUTTONUP, 0, target);
                assert_ne!(GetCapture(), grip);
            };
            drag(0, 4, true, false);
            drag(3, 1, false, true);
            assert_eq!(draft(), original);
            drag(5, 1, false, false);
            let mut expected = original;
            expected.0[1..].rotate_right(1);
            assert_eq!(draft(), expected);
            drag(1, 5, false, false);
            assert_eq!(draft(), original);
            start(calendar, calendar + 1);
            SendMessageW(canvas, WM_LBUTTONUP, 0, calendar + 1);
            let panel = STATE.with(|s| s.borrow().as_ref().unwrap().panel);
            assert!(!panel.is_null() && IsWindowVisible(panel) != 0);
            DestroyWindow(panel);
            let mut app = STATE.with(|s| s.borrow_mut().take().unwrap());
            app.collect_page().unwrap();
            assert_eq!(app.draft.interface.panel_content, original);
            DestroyWindow(app.hwnd);
            app.release_resources();
        }
    });
}

#[test]
fn clock_flyout_modules_follow_native_settings_and_restore_after_editing() {
    on_isolated_desktop(|| unsafe {
        use config::PanelModule::*;
        let path =
            std::env::temp_dir().join(format!("litetray-flyout-{}.json", std::process::id()));
        let mut app = app_for_check(true, 120, &path.with_extension("agenda"));
        app.page = settings::PANEL;
        app.render();
        let up = app.field(panel_settings::UP + 1);
        let hide = app.field(panel_settings::CHECK + 2);
        STATE.with(|s| *s.borrow_mut() = Some(app));
        SendMessageW(up, BM_CLICK, 0, 0);
        SendMessageW(hide, BM_CLICK, 0, 0);
        let mut app = STATE.with(|s| s.borrow_mut().take().unwrap());
        let draft = app.draft.interface.panel_content;
        assert_eq!(draft.0[0].module, Weather);
        assert!(!draft.0[2].visible);
        app.apply_interface_preview();
        let layout = dashboard::Layout::current();
        assert!(layout.area(Calendar).left > 0 && !layout.has(Lunar));
        app.discard_settings_draft();
        assert_eq!(
            app.draft.interface.panel_content,
            config::PanelContent::default()
        );
        for i in [0, 1, 2, 4] {
            SendMessageW(app.field(panel_settings::CHECK + i), BM_SETCHECK, 0, 0);
        }
        app.collect_page().unwrap();
        config::save(&path, &app.draft).unwrap();
        app.saved = config::load(&path).unwrap();
        assert_eq!(app.draft.interface, app.saved.interface);
        assert_eq!(
            app.saved
                .interface
                .panel_content
                .0
                .iter()
                .filter(|i| i.visible)
                .map(|i| i.module)
                .collect::<Vec<_>>(),
            [Agenda]
        );
        app.recreate_resources();
        let anchor = popup::Rect {
            left: 500,
            top: 700,
            right: 580,
            bottom: 740,
        };
        app.show_panel_at(anchor, PanelOrigin::TaskbarClock);
        let panel = app.panel;
        let view = GetDlgItem(panel, dashboard::ID as i32);
        let height = || {
            let mut r = RECT::default();
            GetWindowRect(panel, &mut r);
            r.bottom - r.top
        };
        let compact = height();
        assert!(compact > 0 && IsWindowVisible(view) != 0);
        assert_eq!(IsWindowVisible(GetDlgItem(view, 1000)), 0);
        assert_ne!(IsWindowVisible(GetDlgItem(view, 1103)), 0);
        SendMessageW(GetDlgItem(view, 1103), BM_CLICK, 0, 0);
        assert!(dashboard::editing(view) && height() == compact);
        assert!(dashboard::dismiss_editor(view));
        let mut msg = MSG::default();
        assert_ne!(
            PeekMessageW(
                &mut msg,
                view,
                quick_agenda::CLOSED,
                quick_agenda::CLOSED,
                PM_REMOVE
            ),
            0
        );
        DispatchMessageW(&msg);
        assert!(!dashboard::editing(view));
        assert_eq!(compact, height());
        app.show_panel_at(anchor, PanelOrigin::TaskbarClock);
        assert_eq!(IsWindowVisible(panel), 0);
        app.show_panel_at(anchor, PanelOrigin::TaskbarClock);
        assert_ne!(IsWindowVisible(panel), 0);
        app.close_panel();
        DestroyWindow(app.hwnd);
        app.release_resources();
        std::fs::remove_file(path).unwrap();
    });
}

#[test]
fn almanac_setting_survives_page_cache_and_saved_config() {
    on_isolated_desktop(|| unsafe {
        let path =
            std::env::temp_dir().join(format!("litetray-almanac-{}.json", std::process::id()));
        let mut app = app_for_check(false, 96, &path.with_extension("agenda"));
        app.page = settings::PANEL;
        app.render();
        assert!(app.checked(220));
        SendMessageW(app.field(220), BM_SETCHECK, BST_UNCHECKED as usize, 0);
        app.command(NAV + 7);
        app.command(NAV + settings::PANEL as u16);
        assert!(!app.checked(220));
        app.collect_page().unwrap();
        config::save(&path, &app.draft).unwrap();
        let restored = config::load(&path).unwrap();
        assert!(!restored.clock.show_almanac);
        assert!(restored.clock.show_lunar);
        std::fs::remove_file(&path).unwrap();
        DestroyWindow(app.hwnd);
        app.release_resources();
    });
}

#[test]
#[ignore = "Explicit live network search on a non-input desktop, no profile writes"]
fn live_city_search_populates_native_choices_without_blocking_navigation() {
    on_isolated_desktop(|| unsafe {
        let mut app = app_for_check(
            false,
            96,
            &std::env::temp_dir().join("litetray-live-city-unused.json"),
        );
        app.page = 3;
        app.render();
        let saved = serde_json::to_value(&app.saved).unwrap();
        set_text(app.field(weather_location::QUERY), "深圳");
        let start = Instant::now();
        app.command(weather_location::SEARCH);
        assert!(
            start.elapsed() < Duration::from_millis(100),
            "location lookup blocked the UI thread"
        );
        app.command(NAV + 7);
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.location.active.is_some() && Instant::now() < deadline {
            app.receive();
            thread::sleep(Duration::from_millis(10));
        }
        assert!(
            app.location.active.is_none(),
            "location request did not finish"
        );
        assert!(!app.location.results.is_empty(), "{}", app.location.message);
        app.command(NAV + 3);
        assert!(SendMessageW(app.field(weather_location::CHOICE), CB_GETCOUNT, 0, 0) > 1);
        assert_eq!(serde_json::to_value(&app.saved).unwrap(), saved);
        eprintln!(
            "live native city search: {} choices, remained navigable",
            app.location.results.len()
        );
        DestroyWindow(app.hwnd);
        app.release_resources();
    });
}

#[test]
fn weather_district_search_and_nearby_keep_selected_coordinates_after_save() {
    on_isolated_desktop(|| unsafe {
        let dir = std::env::temp_dir().join(format!(
            "litetray-district-{}-{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap()
        ));
        std::fs::create_dir(&dir).unwrap();
        std::env::set_var("LITETRAY_DATA_DIR", &dir);
        let mut app = app_for_check(false, 96, &dir.join("agenda.json"));
        app.page = 3;
        app.render();
        ShowWindow(app.hwnd, SW_SHOW);
        SetForegroundWindow(app.hwnd);
        set_text(app.field(weather_location::QUERY), "深圳");
        app.command(weather_location::SEARCH);
        let deadline = Instant::now() + Duration::from_secs(4);
        while app.location.active.is_some() && Instant::now() < deadline {
            app.receive();
            thread::sleep(Duration::from_millis(5));
        }
        let index = app
            .location
            .results
            .iter()
            .position(|p| p.name == "南山区")
            .unwrap();
        let combo = app.field(weather_location::CHOICE);
        if GetForegroundWindow() == app.hwnd {
            assert_ne!(SendMessageW(combo, CB_GETDROPPEDSTATE, 0, 0), 0);
            SendMessageW(combo, CB_SHOWDROPDOWN, 0, 0);
        }
        let district = app.location.results[index].clone();
        SendMessageW(
            app.field(weather_location::CHOICE),
            CB_SETCURSEL,
            index + 1,
            0,
        );
        app.choose_location();
        assert_eq!(app.draft.weather.city, "南山区");
        assert_ne!(app.saved.weather.city, app.draft.weather.city);
        let serial = weather_location::begin_for_check(&mut app, true);
        let mut choices = app.location.results.clone();
        choices[0].source = "IPWHOIS";
        app.receive_location(serial, Ok(choices));
        assert_eq!(app.draft.weather.city, "南山区");
        app.command(NAV + 4);
        app.save_with_startup(|_| Ok(())).unwrap();
        let config_path = dir.join("config.json");
        let weather = config::load(&config_path).unwrap().weather;
        assert_eq!(weather.city, "南山区");
        assert_eq!(
            (weather.latitude, weather.longitude),
            (district.latitude, district.longitude)
        );
        app.command(NAV + 3);
        assert_eq!(app.selected(weather_location::CHOICE) as usize, index + 1);
        DestroyWindow(app.hwnd);
        app.release_resources();
        std::fs::remove_file(config_path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    });
}

#[test]
fn weather_city_selection_uses_coordinates_and_keeps_other_drafts() {
    on_isolated_desktop(|| unsafe {
        let mut app = app_for_check(
            false,
            96,
            &std::env::temp_dir().join("litetray-city-ui-unused.json"),
        );
        app.page = 3;
        app.render();
        let old = app.saved.weather.clone();
        for id in [414, 415] {
            let mut bounds = RECT::default();
            assert_ne!(GetWindowRect(app.field(id), &mut bounds), 0);
            assert!(
                (app.scale(64)..=app.scale(80)).contains(&(bounds.right - bounds.left)),
                "numeric field {id} width {}",
                bounds.right - bounds.left
            );
        }
        assert!(app.field(402).is_null() && app.field(403).is_null());
        set_text(app.field(weather_location::QUERY), "深圳");
        app.command(settings::CREDENTIALS);
        set_text(app.field(414), "17");
        set_text(app.field(411), "draft-key-no-network");
        app.command(409);
        assert_eq!(app.text(411), "draft-key-no-network");
        SendMessageW(app.field(410), CB_SETCURSEL, 1, 0);
        app.settings_input(410, CBN_SELCHANGE);
        assert!(app.text(411).is_empty());
        set_text(app.field(411), "draft-key-no-network");
        let inputs = app.input_snapshot();
        app.collect_page().unwrap();
        app.render();
        app.restore_inputs(inputs);
        assert_eq!(app.selected(410), 1);
        assert_eq!(app.text(411), "draft-key-no-network");
        assert_ne!(
            GetWindowLongW(app.field(411), GWL_STYLE) as u32 & WS_VISIBLE,
            0
        );
        assert_eq!(
            GetWindowLongW(app.field(416), GWL_STYLE) as u32 & WS_VISIBLE,
            0
        );
        app.command(NAV + 3);
        app.collect_page().unwrap();
        let serial = weather_location::begin_for_check(&mut app, false);
        app.sync_location_controls();
        assert_eq!(IsWindowEnabled(app.field(weather_location::SEARCH)), 0);
        let places = vec![
            location::Place {
                name: "深圳".into(),
                region: "广东 · 中国".into(),
                latitude: 22.55,
                longitude: 114.06,
                source: "Open-Meteo / GeoNames",
            },
            location::Place {
                name: "深圳".into(),
                region: "福建 · 中国".into(),
                latitude: 24.79,
                longitude: 118.43,
                source: "Open-Meteo / GeoNames",
            },
        ];
        app.tx.send(Event::Location(serial, Ok(places))).unwrap();
        app.receive();
        assert_eq!(
            app.draft.weather.latitude, old.latitude,
            "search never guesses which same-name city the user wants"
        );
        assert_eq!(app.draft.weather.refresh_minutes, 17);
        assert_ne!(IsWindowEnabled(app.field(weather_location::SEARCH)), 0);
        assert_eq!(
            SendMessageW(app.field(weather_location::CHOICE), CB_GETCOUNT, 0, 0),
            3
        );
        SendMessageW(app.field(weather_location::CHOICE), CB_SETCURSEL, 1, 0);
        app.choose_location();
        assert_eq!(
            (app.draft.weather.latitude, app.draft.weather.longitude),
            (22.55, 114.06)
        );
        assert_eq!(
            app.saved.weather.latitude, old.latitude,
            "choosing a place only updates the settings draft"
        );
        app.command(NAV + 4);
        app.command(NAV + 3);
        assert_eq!(app.text(weather_location::QUERY), "深圳");
        assert_eq!(app.draft.weather.refresh_minutes, 17);
        assert_eq!(
            SendMessageW(app.field(weather_location::CHOICE), CB_GETCURSEL, 0, 0),
            1
        );
        app.draft.validate().unwrap();
        let mut failures = vec![];
        audit_native_layout(app.hwnd, "location results", &mut failures);
        assert!(failures.is_empty(), "{}", failures.join("\n"));
        DestroyWindow(app.hwnd);
        app.release_resources();
    });
}

#[test]
fn location_replies_do_not_overwrite_new_queries_or_positions() {
    on_isolated_desktop(|| unsafe {
        let mut app = app_for_check(
            true,
            96,
            &std::env::temp_dir().join("litetray-location-stale-unused.json"),
        );
        app.page = 3;
        app.render();
        let old = app.draft.weather.latitude;
        let place = location::Place {
            name: "香港".into(),
            region: "".into(),
            latitude: 22.2783,
            longitude: 114.1747,
            source: "IPWHOIS",
        };
        let serial = weather_location::begin_for_check(&mut app, true);
        app.location.query = "北京".into();
        app.receive_location(serial, Ok(vec![place.clone()]));
        assert_eq!(app.draft.weather.latitude, old);
        assert!(app.location.message.contains("忽略旧查询"));
        let next = weather_location::begin_for_check(&mut app, true);
        app.receive_location(serial, Ok(vec![place.clone()]));
        assert!(
            app.location.active.is_some(),
            "old delivery cannot complete the new request"
        );
        app.receive_location(next, Err("网络查询失败".into()));
        assert_eq!(app.draft.weather.latitude, old);
        assert!(app.location.active.is_none());
        let serial = weather_location::begin_for_check(&mut app, true);
        app.draft.weather.latitude = 35.;
        app.receive_location(serial, Ok(vec![place.clone()]));
        assert_eq!(app.draft.weather.latitude, 35.);
        let serial = weather_location::begin_for_check(&mut app, true);
        app.page = 4;
        app.render();
        app.receive_location(serial, Ok(vec![place]));
        assert_eq!(app.draft.weather.city, "香港");
        assert_ne!(app.saved.weather.city, "香港");
        app.page = 3;
        app.render();
        assert!(app.text(420).contains("近似位置"));
        assert!(app.text(420).contains("代理"));
        let mut failures = vec![];
        audit_native_layout(app.hwnd, "nearby result", &mut failures);
        assert!(failures.is_empty(), "{}", failures.join("\n"));
        DestroyWindow(app.hwnd);
        app.release_resources();
    });
}

#[test]
fn selected_calendar_day_has_antialiased_corners() {
    on_isolated_desktop(|| unsafe {
        for dark in [false, true] {
            let mut app = app_for_check(
                dark,
                96,
                &std::env::temp_dir().join("litetray-edge-check.json"),
            );
            app.render();
            app.prewarm_panels();
            let dashboard = GetDlgItem(app.panel, dashboard::ID as i32);
            let selection = dashboard::selection(dashboard).unwrap();
            let index = selection
                .grid()
                .iter()
                .position(|d| *d == selection.selected)
                .unwrap();
            let day = GetDlgItem(dashboard, 1000 + index as i32);
            let path = std::env::temp_dir().join(format!("litetray-calendar-edge-{dark}.bmp"));
            write_window(day, &path);
            let bmp = std::fs::read(&path).unwrap();
            let width = i32::from_le_bytes(bmp[18..22].try_into().unwrap()) as usize;
            let t = design::Theme::new(dark);
            // Sample just the corner arc, scaled with the day cell. The arc
            // of a larger cell can fall outside a fixed five-pixel square.
            let corner = width.div_ceil(10);
            for right in [false, true] {
                let mut intermediate = 0;
                for y in 0..corner {
                    for x in 0..corner {
                        let column = if right { width - x - 1 } else { x };
                        let i = 54 + (y * width + column) * 4;
                        let c = rgb(bmp[i + 2] as u32, bmp[i + 1] as u32, bmp[i] as u32);
                        if c != t.surface && c != t.accent {
                            intermediate += 1;
                        }
                    }
                }
                assert!(
                    intermediate >= 3,
                    "date corner (dark={dark}, right={right}) has only {intermediate} blended edge pixels"
                );
            }
            app.close_panel();
            DestroyWindow(app.hwnd);
            app.release_resources();
        }
    });
}

// Concurrent desktop creation can exhaust the 20s child timeout. Queue the
// two kinds of desktop tests in the parent before starting their timers.
static DESKTOP_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

// Exercise real ShowWindow/restore and message routing without showing any
// test window on the user's input desktop. Never call SwitchDesktop.
pub(super) fn on_isolated_desktop(check: impl FnOnce() + Send + 'static) {
    // WinRT/UISettings and registered native classes may keep process-wide
    // desktop state after earlier UI tests. Start a fresh process before
    // creating an alternate desktop instead of mixing both in one process.
    if std::env::var_os("LITETRAY_ISOLATED_SETTINGS_TEST").is_none() {
        use std::{
            os::windows::process::CommandExt,
            process::{Command, Stdio},
        };
        let _guard = DESKTOP_TEST.lock().unwrap_or_else(|err| err.into_inner());
        let name = thread::current().name().unwrap().to_owned();
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.args(["--exact", &name, "--test-threads=1", "--nocapture"]);
        if std::env::args().any(|arg| arg == "--ignored") {
            command.arg("--ignored");
        }
        let mut child = command
            .env("LITETRAY_ISOLATED_SETTINGS_TEST", "1")
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // Drain both pipes while waiting: a long failure report would
        // otherwise fill the pipe, block the child and look like a timeout.
        let drain = |mut pipe: Box<dyn std::io::Read + Send>| {
            thread::spawn(move || {
                let mut text = Vec::new();
                let _ = pipe.read_to_end(&mut text);
                text
            })
        };
        let stdout = drain(Box::new(child.stdout.take().unwrap()));
        let stderr = drain(Box::new(child.stderr.take().unwrap()));
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut timed_out = false;
        while child.try_wait().unwrap().is_none() {
            if Instant::now() >= deadline {
                let _ = child.kill();
                timed_out = true;
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let status = child.wait().unwrap();
        let output = std::process::Output {
            status,
            stdout: stdout.join().unwrap(),
            stderr: stderr.join().unwrap(),
        };
        assert!(
            !timed_out,
            "isolated settings test timed out: {name}
{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            output.status.success(),
            "isolated settings test failed: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            String::from_utf8_lossy(&output.stdout).contains("1 passed"),
            "isolated test did not execute: {name}"
        );
        eprint!("{}", String::from_utf8_lossy(&output.stderr));
        return;
    }
    isolated_desktop_check(check);
}
fn isolated_desktop_check(check: impl FnOnce() + Send + 'static) {
    use windows_sys::Win32::System::StationsAndDesktops::*;
    unsafe {
        let name = wide(&format!(
            "LiteTray.SettingsCheck.{}.{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap()
        ));
        let desktop = CreateDesktopW(name.as_ptr(), null(), null(), 0, GENERIC_ALL, null());
        assert!(
            !desktop.is_null(),
            "cannot create isolated desktop: {}",
            GetLastError()
        );
        let handle = desktop as usize;
        let result = thread::spawn(move || {
            assert_ne!(SetThreadDesktop(handle as HDESK), 0);
            check();
        })
        .join();
        CloseDesktop(desktop);
        if let Err(error) = result {
            std::panic::resume_unwind(error);
        }
    }
}
// Match Start-Process -WindowStyle Hidden, including the first ShowWindow's
// STARTUPINFO override. CREATE_NO_WINDOW alone does not set that override.
fn on_startup_desktop(show: SHOW_WINDOW_CMD, check: impl FnOnce() + Send + 'static) {
    const CHILD: &str = "--skip=litetray-hidden-startup-child";
    if std::env::args().any(|arg| arg == CHILD) {
        unsafe {
            let mut startup: STARTUPINFOW = std::mem::zeroed();
            GetStartupInfoW(&mut startup);
            assert_ne!(startup.dwFlags & STARTF_USESHOWWINDOW, 0);
            assert_eq!(startup.wShowWindow, show as u16);
        }
        isolated_desktop_check(check);
        return;
    }
    use windows_sys::Win32::{Security::SECURITY_ATTRIBUTES, Storage::FileSystem::*};
    let _guard = DESKTOP_TEST.lock().unwrap_or_else(|err| err.into_inner());
    unsafe {
        let name = thread::current().name().unwrap().to_owned();
        let executable = std::env::current_exe().unwrap();
        let log = std::env::temp_dir().join(format!(
            "litetray-hidden-startup-{}-{}.log",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap()
        ));
        let security = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: null_mut(),
            bInheritHandle: 1,
        };
        let output = CreateFileW(
            wide(&log.to_string_lossy()).as_ptr(),
            GENERIC_WRITE,
            FILE_SHARE_READ,
            &security,
            CREATE_ALWAYS,
            FILE_ATTRIBUTE_TEMPORARY,
            null_mut(),
        );
        assert_ne!(output, INVALID_HANDLE_VALUE);
        let startup = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            dwFlags: STARTF_USESHOWWINDOW | STARTF_USESTDHANDLES,
            wShowWindow: show as u16,
            hStdOutput: output,
            hStdError: output,
            ..std::mem::zeroed()
        };
        let mut process: PROCESS_INFORMATION = std::mem::zeroed();
        let mut command = wide(&format!(
            "\"{}\" --exact {name} --test-threads=1 --nocapture {CHILD}",
            executable.display()
        ));
        let created = CreateProcessW(
            wide(&executable.to_string_lossy()).as_ptr(),
            command.as_mut_ptr(),
            null(),
            null(),
            1,
            CREATE_NO_WINDOW,
            null(),
            null(),
            &startup,
            &mut process,
        );
        CloseHandle(output);
        assert_ne!(created, 0, "cannot launch hidden startup test");
        CloseHandle(process.hThread);
        let completed = WaitForSingleObject(process.hProcess, 20_000) == WAIT_OBJECT_0;
        if !completed {
            TerminateProcess(process.hProcess, 1);
            WaitForSingleObject(process.hProcess, 2_000);
        }
        let mut code = 1;
        GetExitCodeProcess(process.hProcess, &mut code);
        CloseHandle(process.hProcess);
        let output = std::fs::read_to_string(&log).unwrap_or_default();
        let _ = std::fs::remove_file(log);
        assert!(
            completed && code == 0,
            "hidden startup test failed: {output}"
        );
    }
}
unsafe fn dispatch_settings_requests() {
    unsafe {
        // Only dispatch messages involved in settings activation. This fixture
        // must not run the production weather or holiday timer workers.
        for _ in 0..8 {
            let mut dispatched = false;
            for kind in [
                WM_COMMAND,
                WM_SHOW_SETTINGS,
                agenda::OPEN_DATE,
                agenda::OPEN_ENTRY,
                agenda::OPEN_ALARMS,
                settings_open::OPEN_FOCUS,
                settings_open::OPEN_WEATHER,
                WM_TRAY,
            ] {
                let mut message: MSG = std::mem::zeroed();
                while PeekMessageW(&mut message, null_mut(), kind, kind, PM_REMOVE) != 0 {
                    DispatchMessageW(&message);
                    dispatched = true;
                }
            }
            if !dispatched {
                break;
            }
        }
    }
}
#[test]
fn weather_refresh_reports_progress_and_results_on_the_flyout() {
    on_isolated_desktop(|| unsafe {
        let mut app = app_for_check(
            true,
            96,
            &std::env::temp_dir().join("litetray-weather-refresh-unused.json"),
        );
        app.saved.weather.enabled = true;
        app.saved.interface.skin = config::Skin::Code;
        app.saved.interface.corners = config::CornerStyle::Square;
        app.saved.interface.calendar_layout = config::CalendarLayout::Stacked;
        app.draft = app.saved.clone();
        app.recreate_resources();
        let now = Utc::now();
        let fixture = serde_json::json!({"utc_offset_seconds": 28800, "current": {
            "time": now.timestamp(), "temperature_2m": 25, "weather_code": 2
        }});
        let mut result = weather::WeatherResult {
            weather: Some(
                weather::parse(
                    config::Provider::OpenMeteo,
                    &fixture,
                    &app.saved.weather,
                    now,
                )
                .unwrap(),
            ),
            cached: false,
            fallback: false,
            attempts: vec![],
            cache_error: None,
        };
        app.weather = Some(result.clone());
        app.prewarm_panels();
        let hwnd = app.hwnd;
        let popup = app.panel_cache[0];
        app.panel = popup;
        let view = GetDlgItem(popup, dashboard::ID as i32);
        let button = GetDlgItem(view, REFRESH as i32);
        ShowWindow(popup, SW_SHOWNOACTIVATE);
        assert_ne!(IsWindowVisible(button), 0);
        STATE.with(|s| *s.borrow_mut() = Some(app));
        let enqueue = |data: &weather::WeatherResult| {
            STATE.with(|s| {
                let state = s.borrow();
                let app = state.as_ref().unwrap();
                app.tx
                    .send(Event::Weather(Box::new((
                        app.saved.weather.clone(),
                        app.saved.proxy.clone(),
                        data.clone(),
                    ))))
                    .unwrap();
            });
        };
        let finish = |data: &weather::WeatherResult| {
            enqueue(data);
            SendMessageW(hwnd, WM_RESULT, 0, 0);
        };
        // Join an automatic request so the real button path needs no network.
        let click = || {
            STATE.with(|s| s.borrow_mut().as_mut().unwrap().weather_busy = true);
            for _ in 0..2 {
                SendMessageW(button, BM_CLICK, 0, 0);
                dispatch_settings_requests();
                assert_eq!(window_text(button), "刷新中…");
            }
        };
        finish(&result);
        assert_eq!(window_text(button), "刷新天气");
        click();
        ShowWindow(popup, SW_HIDE);
        finish(&result);
        ShowWindow(popup, SW_SHOWNOACTIVATE);
        assert_eq!(window_text(button), "已刷新");
        click();
        result.fallback = true;
        finish(&result);
        assert_eq!(window_text(button), "已刷新 · 备用来源");
        click();
        result.fallback = false;
        result.cached = true;
        finish(&result);
        assert_eq!(window_text(button), "刷新失败 · 显示缓存");
        click();
        result.weather = None;
        finish(&result);
        assert_eq!(window_text(button), "刷新失败 · 请重试");
        // A nested message loop can run while the settings window owns App.
        let retry = |timer| {
            let end = Instant::now() + Duration::from_secs(1);
            let mut msg: MSG = std::mem::zeroed();
            loop {
                assert!(Instant::now() < end, "missing retry {timer}");
                if PeekMessageW(&mut msg, hwnd, WM_TIMER, WM_TIMER, PM_REMOVE) != 0
                    && msg.wParam == timer
                {
                    DispatchMessageW(&msg);
                    break;
                }
                thread::sleep(Duration::from_millis(4));
            }
        };
        STATE.with(|s| {
            let mut held = s.borrow_mut();
            held.as_mut().unwrap().weather_busy = true;
            SendMessageW(button, BM_CLICK, 0, 0);
            dispatch_settings_requests();
        });
        retry(weather_refresh::CLICK_RETRY);
        assert_eq!(window_text(button), "刷新中…");
        enqueue(&result);
        STATE.with(|s| {
            let _held = s.borrow_mut();
            SendMessageW(hwnd, WM_RESULT, 0, 0);
        });
        retry(weather_refresh::RESULT_RETRY);
        assert_eq!(window_text(button), "刷新失败 · 请重试");
        STATE.with(|s| {
            let mut state = s.borrow_mut();
            let app = state.as_mut().unwrap();
            assert!(!app.weather_busy);
            if let Feedback::Finished(_, until) = &mut app.weather_feedback {
                *until = Instant::now() + Duration::from_millis(100);
            }
        });
        SendMessageW(hwnd, WM_TIMER, weather_refresh::TIMER, 0);
        retry(weather_refresh::TIMER);
        assert_eq!(window_text(button), "刷新天气");
        STATE.with(|s| {
            let mut state = s.borrow_mut();
            let app = state.as_mut().unwrap();
            app.saved.proxy.mode = config::ProxyMode::Manual;
            app.saved.proxy.port = 0;
        });
        i18n::set_language(Language::En);
        SendMessageW(button, BM_CLICK, 0, 0);
        dispatch_settings_requests();
        assert_eq!(window_text(button), "Refresh failed · Try again");
        assert_eq!(button, GetDlgItem(view, REFRESH as i32));
        STATE.with(|s| {
            let mut app = s.borrow_mut().take().unwrap();
            app.close_panel();
            DestroyWindow(hwnd);
            app.release_resources();
        });
        RoUninitialize();
    });
}

unsafe fn settings_first_click_case(busy: bool, minimized: bool) -> (bool, bool) {
    unsafe {
        let mut app = app_for_check(
            false,
            96,
            &std::env::temp_dir().join("litetray-settings-open-unused.json"),
        );
        app.render();
        app.prewarm_panels();
        let hwnd = app.hwnd;
        let popup = app.panel_cache[0];
        app.panel = popup;
        let calendar = GetDlgItem(popup, dashboard::ID as i32);
        let settings = GetDlgItem(calendar, 40);
        assert!(!settings.is_null());
        if minimized {
            ShowWindow(hwnd, SW_SHOWMINNOACTIVE);
            assert_ne!(IsIconic(hwnd), 0);
        }
        ShowWindow(hwnd, SW_HIDE);
        ShowWindow(popup, SW_SHOWNOACTIVATE);
        STATE.with(|s| *s.borrow_mut() = Some(app));
        // BM_CLICK follows the actual settings icon -> calendar -> popup ->
        // application message chain. Exactly one click, no second command.
        if busy {
            STATE.with(|s| {
                let _held = s.borrow_mut();
                SendMessageW(settings, BM_CLICK, 0, 0);
                dispatch_settings_requests();
            });
        } else {
            SendMessageW(settings, BM_CLICK, 0, 0);
            dispatch_settings_requests();
        }
        // Drain a deferred activation retry, if the implementation uses one.
        let until = Instant::now() + Duration::from_millis(120);
        while Instant::now() < until {
            dispatch_settings_requests();
            let mut message: MSG = std::mem::zeroed();
            while PeekMessageW(&mut message, hwnd, WM_TIMER, WM_TIMER, PM_REMOVE) != 0 {
                if message.wParam != 1 && message.wParam != 2 && message.wParam != 3 {
                    DispatchMessageW(&message);
                }
            }
            thread::sleep(Duration::from_millis(4));
        }
        let result = (IsWindowVisible(hwnd) != 0, IsIconic(hwnd) == 0);
        STATE.with(|s| {
            let mut app = s.borrow_mut().take().unwrap();
            app.close_panel();
            DestroyWindow(hwnd);
            app.release_resources();
        });
        RoUninitialize();
        result
    }
}
#[test]
fn settings_open_gear_raises_a_covered_window_only_after_explicit_click() {
    unsafe extern "system" fn observe_transfer(
        hwnd: HWND,
        msg: u32,
        w: WPARAM,
        l: LPARAM,
        _: usize,
        data: usize,
    ) -> LRESULT {
        unsafe {
            let result = DefSubclassProc(hwnd, msg, w, l);
            if msg == WM_ACTIVATE
                && w & 0xffff == WA_INACTIVE as usize
                && l as HWND == panel::host(hwnd)
            {
                *(data as *mut bool) = IsWindowVisible(hwnd) != 0;
            }
            result
        }
    }
    on_isolated_desktop(|| unsafe {
        let mut app = app_for_check(
            false,
            96,
            &std::env::temp_dir().join("litetray-settings-covered.json"),
        );
        app.render();
        app.prewarm_panels();
        let hwnd = app.hwnd;
        let popup = app.panel;
        let gear = GetDlgItem(GetDlgItem(popup, dashboard::ID as i32), 40);
        assert!(!gear.is_null());
        ShowWindow(hwnd, SW_SHOW);
        let cover = CreateWindowExW(
            0,
            wide("STATIC").as_ptr(),
            wide("Cover").as_ptr(),
            WS_POPUP | WS_VISIBLE,
            0,
            0,
            1280,
            1000,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!cover.is_null());
        let mut visible_during_transfer = false;
        SetWindowSubclass(
            popup,
            Some(observe_transfer),
            99,
            &mut visible_during_transfer as *mut bool as usize,
        );
        STATE.with(|state| *state.borrow_mut() = Some(app));
        for delay in [0, 280] {
            visible_during_transfer = false;
            BringWindowToTop(cover);
            let anchor = popup::Rect {
                left: 0,
                top: 0,
                right: 80,
                bottom: 40,
            };
            panel::open(popup, anchor, true);
            SetActiveWindow(popup);
            assert_eq!(GetActiveWindow(), popup);
            assert_eq!(GetWindow(cover, GW_HWNDNEXT), hwnd, "clock raised settings");
            thread::sleep(Duration::from_millis(delay));
            SendMessageW(gear, BM_CLICK, 0, 0);
            dispatch_settings_requests();
            assert_eq!(IsWindowVisible(popup), 0);
            assert_eq!(
                GetActiveWindow(),
                hwnd,
                "settings lost activation after {delay} ms"
            );
            assert_eq!(
                GetWindow(hwnd, GW_HWNDNEXT),
                cover,
                "settings still covered"
            );
            assert!(
                visible_during_transfer,
                "calendar hid in the middle of the activation handoff"
            );
            assert_eq!(GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST, 0);
        }
        RemoveWindowSubclass(popup, Some(observe_transfer), 99);
        STATE.with(|state| {
            let mut app = state.borrow_mut().take().unwrap();
            app.close_panel();
            DestroyWindow(cover);
            DestroyWindow(hwnd);
            app.release_resources();
        });
        RoUninitialize();
    });
}

#[test]
fn settings_open_first_click_survives_calendar_reentry() {
    on_isolated_desktop(|| unsafe {
        let mut app = app_for_check(
            false,
            96,
            &std::env::temp_dir().join("litetray-settings-calendar-unused.json"),
        );
        app.render();
        app.prewarm_panels();
        let hwnd = app.hwnd;
        let popup = app.panel_cache[0];
        app.panel = popup;
        let view = GetDlgItem(popup, dashboard::ID as i32);
        STATE.with(|s| *s.borrow_mut() = Some(app));
        dashboard::with_borrowed_view(view, || {
            SendMessageW(GetDlgItem(view, 40), BM_CLICK, 0, 0);
        });
        dispatch_settings_requests();
        let shown = IsWindowVisible(hwnd) != 0;
        STATE.with(|s| {
            let mut app = s.borrow_mut().take().unwrap();
            app.close_panel();
            DestroyWindow(hwnd);
            app.release_resources();
        });
        RoUninitialize();
        assert!(
            shown,
            "settings icon click was dropped while calendar view was updating"
        );
    });
}
unsafe fn startup_settings_case(from_calendar: bool) {
    unsafe {
        let mut app = app_for_check(
            false,
            96,
            &std::env::temp_dir().join("litetray-settings-startup-unused.json"),
        );
        app.render();
        let hwnd = app.hwnd;
        let mut icon = null_mut();
        if from_calendar {
            app.prewarm_panels();
            let popup = app.panel_cache[0];
            app.panel = popup;
            // Production opens the calendar with SetWindowPos. Do not pre-hide
            // settings via ShowWindow: that would consume the startup override.
            panel::open(
                popup,
                popup::Rect {
                    left: 0,
                    top: 0,
                    right: 100,
                    bottom: 40,
                },
                false,
            );
            assert_ne!(IsWindowVisible(popup), 0);
            icon = GetDlgItem(GetDlgItem(popup, dashboard::ID as i32), 40);
        }
        assert_eq!(IsWindowVisible(hwnd), 0);
        STATE.with(|s| *s.borrow_mut() = Some(app));
        if from_calendar {
            SendMessageW(icon, BM_CLICK, 0, 0);
        } else {
            SendMessageW(hwnd, WM_SHOW_SETTINGS, 0, 0);
        }
        dispatch_settings_requests();
        wait_settings(hwnd);
        let shown = IsWindowVisible(hwnd) != 0;
        let restored = IsIconic(hwnd) == 0;
        let requested = GetPropW(hwnd, wide("LiteTray.SettingsOpen.Requested").as_ptr()) as usize;
        let completed = GetPropW(hwnd, wide("LiteTray.SettingsOpen.Completed").as_ptr()) as usize;
        STATE.with(|s| {
            let mut app = s.borrow_mut().take().unwrap();
            app.close_panel();
            DestroyWindow(hwnd);
            app.release_resources();
        });
        RoUninitialize();
        assert!(
            shown && restored && requested == 1 && completed == 1,
            "first request after process startup failed: visible={shown}, restored={restored}, requested={requested}, completed={completed}"
        );
    }
}
#[test]
fn settings_open_first_click_after_hidden_process_startup() {
    on_startup_desktop(SW_HIDE, || unsafe { startup_settings_case(true) });
}
unsafe fn startup_organizer_case(entry: u32, busy: u8) {
    unsafe {
        let mut app = app_for_check(
            false,
            96,
            &std::env::temp_dir().join("litetray-organizer-open-unused.json"),
        );
        app.render();
        app.prewarm_panels();
        let hwnd = app.hwnd;
        let popup = app.panel_cache[0];
        app.panel = popup;
        panel::open(
            popup,
            popup::Rect {
                left: 0,
                top: 0,
                right: 100,
                bottom: 40,
            },
            false,
        );
        let view = GetDlgItem(popup, dashboard::ID as i32);
        STATE.with(|s| *s.borrow_mut() = Some(app));
        let click = || {
            if entry == settings_open::OPEN_WEATHER {
                let setup = GetDlgItem(view, 1109);
                assert_ne!(GetWindowLongW(setup, GWL_STYLE) as u32 & WS_VISIBLE, 0);
                SendMessageW(setup, BM_CLICK, 0, 0);
            } else if entry == agenda::OPEN_DATE {
                SendMessageW(GetDlgItem(view, 1106), BM_CLICK, 0, 0);
            } else if entry == settings_open::OPEN_FOCUS {
                SendMessageW(GetDlgItem(view, 1104), BM_CLICK, 0, 0);
                let timers = panel::timer(popup);
                assert!(!timers.is_null());
                assert_eq!(IsWindowVisible(hwnd), 0);
                SendMessageW(GetDlgItem(timers, 4105), BM_CLICK, 0, 0);
            } else {
                SendMessageW(
                    hwnd,
                    entry,
                    0,
                    if entry == WM_TRAY {
                        NIN_BALLOONUSERCLICK as isize
                    } else {
                        0
                    },
                );
            }
            dispatch_settings_requests();
        };
        if busy == 1 {
            STATE.with(|s| {
                let _held = s.borrow_mut();
                click();
            });
        } else if busy == 2 {
            dashboard::with_borrowed_view(view, click);
            // The command was retained by the view's retry timer.
            SendMessageW(view, WM_TIMER, 1106, 0);
        } else {
            click();
        }
        wait_settings(hwnd);
        let shown = IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0;
        let page = STATE.with(|s| s.borrow().as_ref().unwrap().page);
        STATE.with(|s| {
            let mut app = s.borrow_mut().take().unwrap();
            app.close_panel();
            DestroyWindow(hwnd);
            app.release_resources();
        });
        RoUninitialize();
        assert!(
            shown,
            "one organizer click failed to open usable window: entry={entry}, busy={busy}, page={page}"
        );
        assert_eq!(
            page,
            if entry == settings_open::OPEN_WEATHER {
                3
            } else if entry == agenda::OPEN_ALARMS || entry == WM_TRAY {
                6
            } else if entry == settings_open::OPEN_FOCUS {
                9
            } else {
                8
            }
        );
    }
}
#[test]
fn main_open_manage_first_click_after_hidden_process_startup() {
    on_startup_desktop(SW_HIDE, || unsafe {
        startup_organizer_case(agenda::OPEN_DATE, 0)
    });
}
#[test]
fn main_open_manage_first_click_survives_reentrant_dispatch() {
    on_startup_desktop(SW_HIDE, || unsafe {
        startup_organizer_case(agenda::OPEN_DATE, 1)
    });
}
#[test]
fn main_open_alarms_first_click_after_hidden_process_startup() {
    on_startup_desktop(SW_HIDE, || unsafe {
        startup_organizer_case(agenda::OPEN_ALARMS, 0)
    });
}
#[test]
fn main_open_entry_first_click_after_hidden_process_startup() {
    on_startup_desktop(SW_HIDE, || unsafe {
        startup_organizer_case(agenda::OPEN_ENTRY, 0)
    });
}
#[test]
fn main_open_notification_first_click_after_hidden_process_startup() {
    on_startup_desktop(SW_HIDE, || unsafe { startup_organizer_case(WM_TRAY, 0) });
}
#[test]
fn main_open_manage_survives_calendar_borrow() {
    on_startup_desktop(SW_HIDE, || unsafe {
        startup_organizer_case(agenda::OPEN_DATE, 2)
    });
}
#[test]
fn disabled_weather_opens_city_settings_on_the_first_click() {
    on_startup_desktop(SW_HIDE, || unsafe {
        startup_organizer_case(settings_open::OPEN_WEATHER, 1)
    });
}
#[test]
fn main_open_focus_first_click_after_hidden_process_startup() {
    on_startup_desktop(SW_HIDE, || unsafe {
        startup_organizer_case(settings_open::OPEN_FOCUS, 1)
    });
}
#[test]
fn main_open_manage_restores_minimized_startup() {
    on_startup_desktop(SW_SHOWMINIMIZED, || unsafe {
        startup_organizer_case(agenda::OPEN_DATE, 0)
    });
}
#[test]
fn main_open_mixed_entries_restore_once_and_preserve_settings_drafts() {
    on_isolated_desktop(|| unsafe {
        let mut app = app_for_check(
            false,
            96,
            &std::env::temp_dir().join("litetray-mixed-open-unused.json"),
        );
        app.page = 1;
        app.render();
        set_text(app.field(201), "%time% · 跨入口草稿");
        let hwnd = app.hwnd;
        STATE.with(|s| *s.borrow_mut() = Some(app));
        for (index, msg) in [
            agenda::OPEN_DATE,
            agenda::OPEN_ENTRY,
            agenda::OPEN_ALARMS,
            settings_open::OPEN_FOCUS,
            WM_SHOW_SETTINGS,
        ]
        .into_iter()
        .cycle()
        .take(35)
        .enumerate()
        {
            ShowWindow(hwnd, SW_SHOWMINNOACTIVE);
            ShowWindow(hwnd, SW_HIDE);
            STATE.with(|s| {
                let _held = s.borrow_mut();
                SendMessageW(
                    hwnd,
                    msg,
                    if msg == agenda::OPEN_DATE {
                        Local::now().date_naive().num_days_from_ce() as usize
                    } else {
                        0
                    },
                    0,
                );
            });
            wait_settings(hwnd);
            assert_ne!(IsWindowVisible(hwnd), 0, "entry {index} lost");
            assert_eq!(IsIconic(hwnd), 0);
            assert_eq!(
                GetPropW(hwnd, wide("LiteTray.SettingsOpen.Completed").as_ptr()) as usize,
                index + 1
            );
        }
        STATE.with(|s| {
            let mut app = s.borrow_mut().take().unwrap();
            app.command(NAV + 1);
            assert_eq!(app.text(201), "%time% · 跨入口草稿");
            DestroyWindow(hwnd);
            app.release_resources();
        });
        RoUninitialize();
    });
}
#[test]
fn volume_settings_switch_independently_and_survive_cache_and_save() {
    on_isolated_desktop(|| unsafe {
        let path =
            std::env::temp_dir().join(format!("litetray-volume-{}.json", std::process::id()));
        let mut app = app_for_check(false, 96, &path.with_extension("agenda"));
        app.page = 2;
        app.render();
        for (scroll, mute) in [(true, false), (false, true), (false, false), (true, true)] {
            SendMessageW(
                app.field(settings::VOLUME_SCROLL),
                BM_SETCHECK,
                scroll as usize,
                0,
            );
            SendMessageW(
                app.field(settings::VOLUME_MUTE),
                BM_SETCHECK,
                mute as usize,
                0,
            );
            app.command(NAV + 7);
            app.command(NAV + 2);
            assert_eq!(app.checked(settings::VOLUME_SCROLL), scroll);
            assert_eq!(app.checked(settings::VOLUME_MUTE), mute);
            config::save(&path, &app.draft).unwrap();
            let saved = config::load(&path).unwrap();
            assert_eq!(
                (saved.clock.volume_scroll, saved.clock.volume_mute),
                (scroll, mute)
            );
        }
        if let Some(output) = std::env::var_os("LITETRAY_VOLUME_RENDER_DIR") {
            let output = std::path::PathBuf::from(output);
            std::fs::create_dir_all(&output).unwrap();
            for dark in [false, true] {
                app.draft.appearance = if dark {
                    Appearance::Dark
                } else {
                    Appearance::Light
                };
                app.recreate_resources();
                app.render();
                write_window(
                    app.hwnd,
                    &output.join(format!(
                        "volume-{}.bmp",
                        if dark { "dark" } else { "light" }
                    )),
                );
            }
        }
        std::fs::remove_file(path).unwrap();
        DestroyWindow(app.hwnd);
        app.release_resources();
    });
}
#[test]
fn compact_clock_layout_choice_survives_navigation_save_and_frame_creation() {
    on_isolated_desktop(|| unsafe {
        let path =
            std::env::temp_dir().join(format!("litetray-compact-{}.json", std::process::id()));
        let mut app = app_for_check(false, 96, &path.with_extension("agenda"));
        app.page = 1;
        app.render();
        assert_eq!(
            app.selected(settings::COMPACT_LAYOUT),
            0,
            "old profiles default to single line"
        );
        for selected in [1, 0, 1] {
            SendMessageW(
                app.field(settings::COMPACT_LAYOUT),
                CB_SETCURSEL,
                selected,
                0,
            );
            app.command(NAV + 7);
            app.command(NAV + 1);
            assert_eq!(app.selected(settings::COMPACT_LAYOUT), selected);
            config::save(&path, &app.draft).unwrap();
            let saved = config::load(&path).unwrap();
            assert_eq!(saved.clock.compact_two_lines, selected == 1);
            let frame = clock::frame(&saved.clock, "晴 24°C", Local::now());
            assert_eq!(frame.style.compact_two_lines, selected == 1);
            frame.validate().unwrap();
        }
        DestroyWindow(app.hwnd);
        app.release_resources();
        std::fs::remove_file(path).unwrap();
    });
}
#[test]
fn settings_open_first_request_after_hidden_process_startup() {
    on_startup_desktop(SW_HIDE, || unsafe { startup_settings_case(false) });
}
#[test]
fn settings_open_first_click_after_normal_process_startup() {
    on_startup_desktop(SW_SHOWNORMAL, || unsafe { startup_settings_case(true) });
}
#[test]
fn settings_open_first_request_after_minimized_process_startup() {
    on_startup_desktop(SW_SHOWMINIMIZED, || unsafe { startup_settings_case(false) });
}
#[test]
fn settings_open_first_click_from_hidden_window() {
    on_isolated_desktop(|| unsafe {
        let (shown, restored) = settings_first_click_case(false, false);
        assert!(
            shown && restored,
            "first settings click did not show a usable window: visible={shown}, restored={restored}"
        );
    });
}
#[test]
fn settings_open_first_click_survives_reentrant_dispatch() {
    on_isolated_desktop(|| unsafe {
        let (shown, restored) = settings_first_click_case(true, false);
        assert!(
            shown && restored,
            "first settings click was lost during nested message dispatch: visible={shown}, restored={restored}"
        );
    });
}
#[test]
fn settings_open_first_click_restores_a_previously_minimized_window() {
    on_isolated_desktop(|| unsafe {
        let (shown, restored) = settings_first_click_case(false, true);
        assert!(
            shown && restored,
            "first settings click left the window minimized: visible={shown}, restored={restored}"
        );
    });
}
#[test]
fn settings_open_centers_hidden_window_on_each_source_monitor() {
    on_isolated_desktop(|| unsafe {
        let mut app = app_for_check(
            false,
            96,
            &std::env::temp_dir().join("litetray-settings-center-unused.json"),
        );
        app.render();
        app.prewarm_panels();
        let hwnd = app.hwnd;
        let monitors: Vec<_> = app
            .panel_cache
            .iter()
            .map(|&p| MonitorFromWindow(p, MONITOR_DEFAULTTONEAREST))
            .collect();
        assert!(!monitors.is_empty());
        STATE.with(|s| *s.borrow_mut() = Some(app));
        let bounds = || {
            let mut r = RECT::default();
            assert_ne!(GetWindowRect(hwnd, &mut r), 0);
            (r.left, r.top, r.right, r.bottom)
        };
        for (index, monitor) in monitors
            .iter()
            .chain(monitors.iter().rev())
            .copied()
            .enumerate()
        {
            ShowWindow(hwnd, SW_HIDE);
            let (x, y, old_right, old_bottom) = bounds();
            let initial_dpi = GetDpiForWindow(hwnd) as i32;
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            assert_ne!(GetMonitorInfoW(monitor, &mut info), 0);
            let work = info.rcWork;
            let popup = STATE.with(|s| {
                let mut state = s.borrow_mut();
                let app = state.as_mut().unwrap();
                app.prepare_panel_at(
                    popup::Rect {
                        left: work.right - 100,
                        right: work.right,
                        top: work.bottom,
                        bottom: work.bottom + 1,
                    },
                    PanelOrigin::TaskbarClock,
                )
                .unwrap()
            });
            let dpi = GetDpiForWindow(popup);
            let open = || {
                ShowWindow(popup, SW_SHOWNOACTIVATE);
                let button = GetDlgItem(GetDlgItem(popup, dashboard::ID as i32), 40);
                assert!(!button.is_null());
                SendMessageW(button, BM_CLICK, 0, 0);
                dispatch_settings_requests();
                assert_ne!(IsWindowVisible(hwnd), 0);
                assert_ne!(IsWindow(popup), 0);
                assert_eq!(IsWindowVisible(popup), 0);
            };
            open();
            let (left, top, right, bottom) = bounds();
            assert_eq!(GetDpiForWindow(hwnd), dpi);
            let scaled = |size| size * dpi as i32 / initial_dpi;
            let width = scaled(old_right - x).min(work.right - work.left);
            let height = scaled(old_bottom - y).min(work.bottom - work.top);
            assert!((right - left - width).abs() <= 1);
            assert!((bottom - top - height).abs() <= 1);
            assert!(
                left >= work.left
                    && top >= work.top
                    && right <= work.right
                    && bottom <= work.bottom
            );
            assert!((left + right - work.left - work.right).abs() <= 1);
            assert!((top + bottom - work.top - work.bottom).abs() <= 1);
            SetWindowPos(
                hwnd,
                null_mut(),
                work.left,
                work.top,
                0,
                0,
                SWP_NOZORDER | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            let moved = bounds();
            open();
            assert_eq!(
                bounds(),
                moved,
                "raising visible settings should preserve its position"
            );
            if index == 0 {
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    work.left,
                    work.top,
                    work.right - work.left,
                    work.bottom - work.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
        STATE.with(|s| {
            let mut app = s.borrow_mut().take().unwrap();
            app.close_panel();
            DestroyWindow(hwnd);
            app.release_resources();
        });
        RoUninitialize();
    });
}

#[test]
fn settings_open_handoff_keeps_source_until_settings_are_shown() {
    on_isolated_desktop(|| unsafe {
        struct Probe {
            source: HWND,
            shown: bool,
            source_visible_when_shown: bool,
        }
        unsafe extern "system" fn probe(
            hwnd: HWND,
            msg: u32,
            w: WPARAM,
            l: LPARAM,
            _id: usize,
            data: usize,
        ) -> LRESULT {
            unsafe {
                if msg == WM_SHOWWINDOW && w != 0 {
                    let probe = &mut *(data as *mut Probe);
                    probe.shown = true;
                    probe.source_visible_when_shown = IsWindowVisible(probe.source) != 0;
                }
                DefSubclassProc(hwnd, msg, w, l)
            }
        }
        for detached in [false, true] {
            let mut app = app_for_check(
                false,
                96,
                &std::env::temp_dir().join("litetray-settings-handoff-unused.json"),
            );
            app.render();
            app.prewarm_panels();
            let hwnd = app.hwnd;
            let popup = app.panel_cache[0];
            app.panel = popup;
            panel::set_detached(popup, detached);
            ShowWindow(popup, SW_SHOWNOACTIVATE);
            let mut log = Probe {
                source: popup,
                shown: false,
                source_visible_when_shown: false,
            };
            SetWindowSubclass(hwnd, Some(probe), 99, &mut log as *mut _ as usize);
            STATE.with(|s| *s.borrow_mut() = Some(app));
            SendMessageW(
                GetDlgItem(GetDlgItem(popup, dashboard::ID as i32), 40),
                BM_CLICK,
                0,
                0,
            );
            dispatch_settings_requests();
            let usable = IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0;
            let source_visible = IsWindowVisible(popup) != 0;
            RemoveWindowSubclass(hwnd, Some(probe), 99);
            STATE.with(|s| {
                let mut app = s.borrow_mut().take().unwrap();
                app.close_panel();
                DestroyWindow(hwnd);
                app.release_resources();
            });
            RoUninitialize();
            assert!(usable && log.shown);
            assert!(
                log.source_visible_when_shown,
                "settings handoff hides the source before showing its destination"
            );
            assert_eq!(
                source_visible, detached,
                "only the originating attached popup should close"
            );
        }
    });
}
unsafe fn wait_settings(hwnd: HWND) {
    unsafe {
        let deadline = Instant::now() + Duration::from_millis(200);
        while Instant::now() < deadline {
            dispatch_settings_requests();
            let mut message: MSG = std::mem::zeroed();
            while PeekMessageW(&mut message, hwnd, WM_TIMER, WM_TIMER, PM_REMOVE) != 0 {
                if message.wParam == 74 {
                    DispatchMessageW(&message);
                }
            }
            if IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 {
                return;
            }
            thread::sleep(Duration::from_millis(4));
        }
    }
}
#[test]
fn settings_open_single_request_waits_for_modal_owner_and_can_be_cancelled() {
    on_isolated_desktop(|| unsafe {
        let mut app = app_for_check(
            false,
            96,
            &std::env::temp_dir().join("litetray-settings-modal-unused.json"),
        );
        app.render();
        let hwnd = app.hwnd;
        STATE.with(|s| *s.borrow_mut() = Some(app));
        EnableWindow(hwnd, 0);
        SendMessageW(hwnd, WM_SHOW_SETTINGS, 0, 0);
        wait_settings(hwnd);
        assert_eq!(
            IsWindowVisible(hwnd),
            0,
            "do not activate a disabled modal owner"
        );
        EnableWindow(hwnd, 1);
        wait_settings(hwnd);
        assert_ne!(
            IsWindowVisible(hwnd),
            0,
            "one request must survive the entire modal loop"
        );
        assert_eq!(
            GetPropW(hwnd, wide("LiteTray.SettingsOpen.Completed").as_ptr()) as usize,
            1
        );
        ShowWindow(hwnd, SW_HIDE);
        STATE.with(|s| {
            let _held = s.borrow_mut();
            SendMessageW(hwnd, WM_SHOW_SETTINGS, 0, 0);
            SendMessageW(hwnd, WM_CLOSE, 0, 0);
        });
        wait_settings(hwnd);
        assert_eq!(
            IsWindowVisible(hwnd),
            0,
            "a cancelled pending open must not reappear later"
        );
        STATE.with(|s| {
            let mut app = s.borrow_mut().take().unwrap();
            DestroyWindow(hwnd);
            app.release_resources();
        });
        RoUninitialize();
    });
}
#[test]
fn settings_open_handles_one_hundred_first_clicks_across_all_settings_entries() {
    on_isolated_desktop(|| unsafe {
        let mut app = app_for_check(
            false,
            96,
            &std::env::temp_dir().join("litetray-settings-repeat-unused.json"),
        );
        app.page = 1;
        app.render();
        app.prewarm_panels();
        let hwnd = app.hwnd;
        let popup = app.panel_cache[0];
        app.panel = popup;
        let icon = GetDlgItem(GetDlgItem(popup, dashboard::ID as i32), 40);
        let template = app.field(201);
        set_text(template, "%time% · 未保存草稿");
        STATE.with(|s| *s.borrow_mut() = Some(app));
        for index in 0..100 {
            if index % 4 == 0 {
                ShowWindow(hwnd, SW_SHOWMINNOACTIVE);
            }
            ShowWindow(hwnd, SW_HIDE);
            ShowWindow(popup, SW_SHOWNOACTIVATE);
            let click = || {
                match index % 3 {
                    0 => {
                        SendMessageW(icon, BM_CLICK, 0, 0);
                    }
                    1 => {
                        PostMessageW(hwnd, WM_COMMAND, 40, 0);
                    }
                    _ => {
                        PostMessageW(hwnd, WM_SHOW_SETTINGS, 0, 0);
                    }
                }
                dispatch_settings_requests();
            };
            if index % 2 == 0 {
                STATE.with(|s| {
                    let _held = s.borrow_mut();
                    click();
                });
            } else {
                click();
            }
            wait_settings(hwnd);
            assert_ne!(IsWindowVisible(hwnd), 0, "click {index} was lost");
            assert_eq!(IsIconic(hwnd), 0, "click {index} failed to restore");
            assert_eq!(
                GetPropW(hwnd, wide("LiteTray.SettingsOpen.Completed").as_ptr()) as usize,
                index + 1,
                "one click must complete exactly once"
            );
            let draft = STATE.with(|s| s.borrow().as_ref().unwrap().text(201));
            assert_eq!(
                draft, "%time% · 未保存草稿",
                "native restore must preserve edits"
            );
        }
        STATE.with(|s| {
            let mut app = s.borrow_mut().take().unwrap();
            app.close_panel();
            DestroyWindow(hwnd);
            app.release_resources();
        });
        RoUninitialize();
    });
}
pub(super) unsafe fn assert_external_foreground() {
    unsafe {
        // A shared interactive desktop may change naturally during a test.
        // Fail if any window of the hidden test process took foreground.
        let mut process = 0;
        GetWindowThreadProcessId(GetForegroundWindow(), &mut process);
        assert_ne!(
            process,
            GetCurrentProcessId(),
            "hidden QA process took foreground"
        );
    }
}
#[test]
#[ignore = "interactive settings resource soak on an isolated desktop"]
fn settings_resource_soak() {
    on_isolated_desktop(|| unsafe {
        let path = std::env::temp_dir().join("litetray-resource-soak-unused.json");
        let mut app = app_for_check(true, 96, &path);
        let rounds = std::env::var("LITETRAY_SOAK_ROUNDS")
            .ok()
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(8);
        let mut initial = None;
        let usage = || {
            [
                GetGuiResources(GetCurrentProcess(), 0),
                GetGuiResources(GetCurrentProcess(), 1),
            ]
        };
        for round in 0..rounds {
            let (size, skin) = match round % 4 {
                0 => (14, config::Skin::default()),
                1 => (16, config::Skin::Code),
                2 => (20, config::Skin::default()),
                _ => (12, config::Skin::Code),
            };
            app.draft.interface.font_size = size;
            app.draft.interface.skin = skin;
            app.saved.interface = app.draft.interface.clone();
            app.recreate_resources();
            SetWindowPos(
                app.hwnd,
                null_mut(),
                0,
                0,
                app.scale(1060 + (round % 2) as i32 * 120),
                app.scale(820 + (round % 2) as i32 * 90),
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
            app.page = 1;
            app.render();
            ShowWindow(app.hwnd, SW_SHOWNOACTIVATE);
            // NAV itself aliases the flyout editor. Visit each actual tab,
            // returning to the clock before comparing resource counts.
            for page in (2..PAGES.len()).chain([1]) {
                app.command(NAV + page as u16);
                assert_eq!(app.page, page);
                RedrawWindow(
                    app.hwnd,
                    null(),
                    null_mut(),
                    RDW_UPDATENOW | RDW_ALLCHILDREN,
                );
            }
            if round % 4 == 3 {
                let stats = usage();
                eprintln!("round={} gdi={} user={}", round + 1, stats[0], stats[1]);
                let baseline = initial.get_or_insert(stats);
                for i in 0..2 {
                    assert!(
                        stats[i] <= baseline[i] + 16,
                        "resource growth: {baseline:?} to {stats:?}"
                    );
                }
            }
        }
        DestroyWindow(app.hwnd);
        app.release_resources();
        eprintln!("after destruction {:?}", usage());
        RoUninitialize();
    });
}

#[test]
fn design_page_first_visit_and_drag_latency() {
    on_isolated_desktop(|| unsafe {
        let path = std::env::temp_dir().join("litetray-design-latency-unused.json");
        let mut app = app_for_check(true, 144, &path);
        app.saved.interface.style = match std::env::var("LITETRAY_TEST_MATERIAL").as_deref() {
            Ok("glass") => config::InterfaceStyle::LiquidGlass,
            Ok("soft") => config::InterfaceStyle::SoftSkeuomorphic,
            _ => config::InterfaceStyle::RefinedNative,
        };
        app.saved.interface.skin = config::Skin::Code;
        app.saved.interface.calendar_layout = config::CalendarLayout::Stacked;
        for item in &mut app.saved.interface.panel_content.0 {
            item.visible = true;
        }
        app.draft.interface = app.saved.interface.clone();
        app.recreate_resources();
        app.page = 8;
        app.render();
        let root = app.hwnd;
        ShowWindow(root, SW_SHOWNOACTIVATE);
        let paint = || {
            RedrawWindow(root, null(), null_mut(), RDW_UPDATENOW | RDW_ALLCHILDREN);
            GdiFlush();
        };
        paint();
        eprintln!(
            "material={:?} glass={} dpi={}",
            app.draft.interface.style,
            interface::glass_active(root),
            GetDpiForWindow(root)
        );
        if std::env::var_os("LITETRAY_TEST_IMMEDIATE_VISIT").is_none() {
            let start = Instant::now();
            assert!(app.prebuild_settings_page());
            let first = start.elapsed().as_micros();
            assert!(app.prebuild_settings_page());
            eprintln!(
                "preload us: panel={first} appearance={}",
                start.elapsed().as_micros() - first
            );
        }
        STATE.with(|s| *s.borrow_mut() = Some(app));
        let input = |hwnd, msg, w, l| {
            let start = Instant::now();
            SendMessageW(hwnd, msg, w, l);
            let command = start.elapsed().as_micros();
            paint();
            (command, start.elapsed().as_micros())
        };
        let field = |id| STATE.with(|s| s.borrow().as_ref().unwrap().field(id));
        for round in 0..3 {
            let visit = input(field(settings::main_id(settings::PANEL)), BM_CLICK, 0, 0);
            let grip = field(panel_settings::GRIP);
            assert!(!grip.is_null());
            let down = input(grip, WM_LBUTTONDOWN, 1, 0);
            assert_eq!(GetCapture(), grip);
            let mut moves = Vec::new();
            for row in [1, 2, 3, 4, 5, 4, 3, 2, 1, 0] {
                let mut pt = POINT { x: 5, y: 10 };
                MapWindowPoints(field(panel_settings::GRIP + row), grip, &mut pt, 1);
                moves.push(input(
                    grip,
                    WM_MOUSEMOVE,
                    1,
                    ((pt.y as u16 as isize) << 16) | 5,
                ));
            }
            let up = input(grip, WM_LBUTTONUP, 0, 0);
            assert_ne!(GetCapture(), grip);
            let canvas = field(appearance_settings::PREVIEW);
            let mut bounds = RECT::default();
            GetClientRect(canvas, &mut bounds);
            let point =
                |y| ((bounds.bottom * y / 100) as isize) << 16 | (bounds.right / 2) as isize;
            input(canvas, WM_LBUTTONDOWN, 1, point(25));
            assert_eq!(GetCapture(), canvas);
            let direct = [46, 60, 70, 80, 90].map(|y| input(canvas, WM_MOUSEMOVE, 1, point(y)));
            input(canvas, WM_KEYDOWN, VK_ESCAPE as usize, 0);
            assert_ne!(GetCapture(), canvas);
            let appearance = input(
                field(NAV + appearance_settings::PAGE as u16),
                BM_CLICK,
                0,
                0,
            );
            eprintln!(
                "design {round} us (dispatch,total): visit={visit:?} down={down:?} drag={moves:?} up={up:?} direct={direct:?} appearance={appearance:?}"
            );
            input(field(settings::main_id(8)), BM_CLICK, 0, 0);
        }
        let mut app = STATE.with(|s| s.borrow_mut().take().unwrap());
        DestroyWindow(root);
        app.release_resources();
    });
}

#[test]
fn settings_clock_navigation_stays_responsive() {
    on_isolated_desktop(|| unsafe {
        let mut app = app_for_check(
            false,
            96,
            &std::env::temp_dir().join("litetray-navigation-latency-unused.json"),
        );
        app.page = 1;
        app.render();
        ShowWindow(app.hwnd, SW_SHOWNOACTIVATE);
        UpdateWindow(app.hwnd);
        let recording = navigation_timing::begin();
        let cold_start = Instant::now();
        let command_timing = navigation_timing::scope(navigation_timing::Phase::Command);
        app.command(NAV + 7);
        drop(command_timing);
        let paint_timing = navigation_timing::scope(navigation_timing::Phase::SynchronousPaint);
        RedrawWindow(
            app.hwnd,
            null(),
            null_mut(),
            RDW_UPDATENOW | RDW_ALLCHILDREN,
        );
        drop(paint_timing);
        let cold = cold_start.elapsed().as_micros();
        let cold_phases = recording.finish();
        app.command(NAV + 1);
        let mut samples = vec![];
        for index in 0..16 {
            let start = Instant::now();
            app.command(NAV + if index % 2 == 0 { 7 } else { 1 });
            RedrawWindow(
                app.hwnd,
                null(),
                null_mut(),
                RDW_UPDATENOW | RDW_ALLCHILDREN,
            );
            samples.push(start.elapsed().as_micros());
        }
        samples.sort_unstable();
        let p95 = samples[15];
        let median = samples[8];
        let fonts = widgets::fonts().len();
        DestroyWindow(app.hwnd);
        app.release_resources();
        RoUninitialize();
        eprintln!(
            "clock/settings navigation: fonts={fonts}, cold={cold}us, median={median}us, p95={p95}us"
        );
        cold_phases.print();
        assert!(
            cold < 100_000,
            "first clock page switch blocked UI for {cold}us"
        );
        assert!(
            p95 < 50_000,
            "clock page switching blocked UI for {p95}us (median {median}us, fonts {fonts})"
        );
    });
}

#[test]
fn compatibility_results_update_controls_without_rebuilding_or_switching_pages() {
    on_isolated_desktop(|| unsafe {
        use chronotray::compatibility::{Feature, FeatureStatus, ModuleStatus};
        let mut app = app_for_check(
            false,
            96,
            &std::env::temp_dir().join("litetray-compatibility-ui-unused.json"),
        );
        app.saved.tray.enabled = false;
        app.draft.tray.enabled = false;
        let saved = serde_json::to_value(&app.saved).unwrap();
        let draft = serde_json::to_value(&app.draft).unwrap();
        app.compatibility.snapshot = None;
        app.compatibility.busy = true;
        app.page = compatibility::PAGE;
        app.render();
        let page = app.page_host;
        let status = app.field(955);
        let clock = app.field(720);
        assert_eq!(IsWindowEnabled(app.field(compatibility::CHECK)), 0);
        assert_eq!(IsWindowEnabled(app.field(compatibility::EXPORT)), 0);
        assert!(window_text(status).contains("正在检查"));
        app.tx
            .send(Event::Compatibility(Ok(Box::new(
                compatibility_snapshot_for_check(),
            ))))
            .unwrap();
        app.receive();
        assert_eq!(app.page_host, page);
        assert_eq!(app.field(955), status);
        assert_eq!(app.field(720), clock);
        assert_ne!(IsWindowEnabled(app.field(compatibility::CHECK)), 0);
        assert_ne!(IsWindowEnabled(app.field(compatibility::EXPORT)), 0);
        assert!(window_text(status).contains("上次检查"));
        assert_eq!(window_text(clock), "已适配");
        assert_eq!(window_text(app.field(721)), "已适配");
        assert_eq!(window_text(app.field(722)), "已适配");
        assert_eq!(window_text(app.field(723)), "已关闭");
        assert_eq!(window_text(app.field(724)), "需启用时钟");
        assert_eq!(window_text(app.field(725)), "已关闭");
        assert!(window_text(app.field(954)).contains("这台电脑已适配"));
        assert_eq!(IsWindowEnabled(app.field(compatibility::OPEN_REPORT)), 0);
        app.command(compatibility::DETAILS);
        assert!(window_text(app.field(972)).contains("此版本暂无实测记录"));
        app.command(compatibility::DETAILS);

        let mut partial = compatibility_snapshot_for_check();
        partial.report.all_profile_images_matched = false;
        partial.report.modules[2].status = ModuleStatus::UnknownImage;
        partial.report.modules[2].reason = Some("synthetic tray mismatch".into());
        for feature in &mut partial.report.features {
            if matches!(
                feature.feature,
                Feature::TrayMirroring | Feature::SystemAreas
            ) {
                feature.status = FeatureStatus::UnsupportedModules;
                feature.reasons = vec!["synthetic tray mismatch".into()];
            }
        }
        app.tx
            .send(Event::Compatibility(Ok(Box::new(partial))))
            .unwrap();
        app.receive();
        assert_eq!(app.field(720), clock);
        assert_eq!(window_text(clock), "已适配");
        assert_eq!(window_text(app.field(722)), "待适配");
        assert!(window_text(app.field(954)).contains("部分功能已适配"));
        app.command(compatibility::DETAILS);
        assert!(window_text(app.field(972)).contains("不能套用"));
        app.command(compatibility::DETAILS);

        let mut unsupported = compatibility_snapshot_for_check();
        for feature in &mut unsupported.report.features {
            feature.status = FeatureStatus::UnsupportedModules;
        }
        app.receive_compatibility(Ok(Box::new(unsupported)));
        assert_eq!(window_text(app.field(954)), "这台电脑尚未适配");
        assert!(window_text(app.field(726)).contains("联网尝试自动适配"));
        assert_eq!(window_text(clock), "待适配");
        assert!(
            !GetPropW(
                app.field(compatibility::CLOCK_SETTINGS),
                wide("LiteTray.Primary").as_ptr()
            )
            .is_null()
        );

        // These shortcuts navigate only; inspecting compatibility must never
        // enable taskbar access or save unrelated settings as a side effect.
        app.command(compatibility::CLOCK_SETTINGS);
        assert_eq!(app.page, 1);
        app.command(NAV + compatibility::PAGE as u16);
        app.command(compatibility::TRAY_SETTINGS);
        assert_eq!(app.page, 2);
        app.command(NAV + compatibility::PAGE as u16);

        app.command(NAV + 7);
        let other_page = app.page_host;
        let other_control = app.field(205);
        let completed = app.compatibility.snapshot.as_ref().unwrap().checked_at;
        app.compatibility.busy = true;
        app.compatibility.export_busy = true;
        app.tx
            .send(Event::Compatibility(Err("synthetic rescan failure".into())))
            .unwrap();
        let export = std::env::temp_dir().join("compatibility-display-only.json");
        app.tx
            .send(Event::CompatibilityExport(Ok(export.clone())))
            .unwrap();
        app.receive();
        assert_eq!(app.page, 7);
        assert_eq!(app.page_host, other_page);
        assert_eq!(app.field(205), other_control);
        assert_eq!(
            app.compatibility.snapshot.as_ref().unwrap().checked_at,
            completed
        );
        assert!(!app.compatibility.busy && !app.compatibility.export_busy);
        app.command(NAV + compatibility::PAGE as u16);
        assert!(window_text(app.field(955)).contains("本次检查失败"));
        assert!(window_text(app.field(955)).contains("上次结果"));
        assert!(window_text(app.field(955)).contains("上次检查"));
        assert_ne!(IsWindowEnabled(app.field(compatibility::OPEN_REPORT)), 0);
        app.command(compatibility::DETAILS);
        assert!(window_text(app.field(972)).contains(&export.display().to_string()));
        assert!(window_text(app.field(972)).contains("synthetic rescan failure"));
        assert!(window_text(app.field(956)).contains("报告已保存"));
        app.tx
            .send(Event::CompatibilityExport(Err(
                "synthetic export failure".into()
            )))
            .unwrap();
        app.receive();
        assert!(window_text(app.field(956)).contains("报告保存失败"));
        assert!(window_text(app.field(STATUS)).is_empty());

        // An initial failure has details but no previous snapshot. Rebuilding
        // during a retry must not strand newly visible details below the page.
        app.compatibility = compatibility::State {
            attempted: true,
            details_open: true,
            error: Some("first check failed".into()),
            ..Default::default()
        };
        app.render();
        app.compatibility.error = None;
        app.compatibility.busy = true;
        app.render();
        let mut range = SCROLLINFO {
            cbSize: size_of::<SCROLLINFO>() as u32,
            fMask: SIF_ALL,
            ..std::mem::zeroed()
        };
        GetScrollInfo(app.page_host, SB_VERT, &mut range);
        let collapsed_range = range.nMax;
        app.receive_compatibility(Ok(Box::new(compatibility_snapshot_for_check())));
        GetScrollInfo(app.page_host, SB_VERT, &mut range);
        assert!(range.nMax > collapsed_range);
        assert_ne!(
            GetWindowLongW(app.field(972), GWL_STYLE) as u32 & WS_VISIBLE,
            0
        );
        assert_eq!(serde_json::to_value(&app.saved).unwrap(), saved);
        assert_eq!(serde_json::to_value(&app.draft).unwrap(), draft);
        assert_eq!(IsWindowVisible(app.hwnd), 0);
        assert!(
            app.rx.try_recv().is_err(),
            "fixtures must not start detection workers"
        );
        assert_external_foreground();
        DestroyWindow(app.hwnd);
        app.release_resources();
    });
}

#[test]
#[ignore = "explicit disk-only E2E: reads current Windows modules on a private desktop"]
fn compatibility_check_worker_and_export_preserve_the_real_disk_snapshot() {
    on_isolated_desktop(|| unsafe {
        struct TestProfile {
            directory: std::path::PathBuf,
            parent: std::path::PathBuf,
            previous: Option<std::ffi::OsString>,
        }
        impl Drop for TestProfile {
            fn drop(&mut self) {
                // The harness starts a dedicated process before changing the
                // environment; this cannot redirect another test/user's data.
                unsafe {
                    if let Some(previous) = &self.previous {
                        std::env::set_var("LITETRAY_DATA_DIR", previous);
                    } else {
                        std::env::remove_var("LITETRAY_DATA_DIR");
                    }
                }
                if let Ok(resolved) = std::fs::canonicalize(&self.directory)
                    && resolved == self.directory
                    && resolved.parent() == Some(self.parent.as_path())
                {
                    // Resolve and verify the exact test-created directory
                    // immediately before deleting this temporary tree.
                    let _ = std::fs::remove_dir_all(resolved);
                }
            }
        }
        let started = Instant::now();
        let deadline = started + Duration::from_secs(15);
        assert!(std::env::var_os("LITETRAY_ISOLATED_SETTINGS_TEST").is_some());
        let parent = std::fs::canonicalize(std::env::temp_dir()).unwrap();
        let directory = parent.join(format!(
            "litetray-compatibility-worker-e2e-{}-{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap()
        ));
        std::fs::create_dir(&directory).unwrap();
        let profile = TestProfile {
            directory: std::fs::canonicalize(directory).unwrap(),
            parent,
            previous: std::env::var_os("LITETRAY_DATA_DIR"),
        };
        assert_eq!(profile.directory.parent(), Some(profile.parent.as_path()));
        std::env::set_var("LITETRAY_DATA_DIR", &profile.directory);
        assert_eq!(config::data_dir(), profile.directory);

        let mut app = app_for_check(false, 96, &profile.directory.join("agenda.json"));
        assert!(app.taskbar.is_none() && app.preview.is_none());
        let saved = serde_json::to_value(&app.saved).unwrap();
        let draft = serde_json::to_value(&app.draft).unwrap();
        // Replace the display fixture. Only the real CHECK command can fill
        // this state; suppress auto-start so the explicit button is exercised.
        app.compatibility = compatibility::State {
            attempted: true,
            ..Default::default()
        };
        app.page = compatibility::PAGE;
        app.render();
        assert!(app.rx.try_recv().is_err());
        app.command(compatibility::CHECK);
        assert!(app.compatibility.busy);
        assert_eq!(IsWindowEnabled(app.field(compatibility::CHECK)), 0);
        app.command(NAV + 4);
        let other_page = app.page_host;

        // Poll the actual typed worker channel without dispatching unrelated
        // native messages. Put the same event back for App::receive; no result
        // is fabricated and the normal UI event dispatcher still consumes it.
        let receive_worker = |app: &mut App, exporting: bool| {
            loop {
                assert!(
                    Instant::now() < deadline,
                    "compatibility worker E2E exceeded 15 seconds"
                );
                match app.rx.try_recv() {
                    Ok(event) => {
                        match &event {
                            Event::Compatibility(result) if !exporting => {
                                assert!(result.is_ok(), "real disk collector failed: {result:?}");
                            }
                            Event::CompatibilityExport(result) if exporting => {
                                assert!(result.is_ok(), "real export worker failed: {result:?}");
                            }
                            _ => {
                                panic!("unexpected event in the isolated compatibility worker test")
                            }
                        }
                        app.tx.send(event).unwrap();
                        app.receive();
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => thread::sleep(Duration::from_millis(5)),
                    Err(mpsc::TryRecvError::Disconnected) => {
                        panic!("compatibility worker channel disconnected")
                    }
                }
            }
        };
        receive_worker(&mut app, false);
        assert!(!app.compatibility.busy);
        assert!(app.compatibility.error.is_none());
        assert_eq!(
            app.page, 4,
            "completion must not navigate back to compatibility"
        );
        assert_eq!(app.page_host, other_page);
        let snapshot = app.compatibility.snapshot.clone().unwrap();
        assert_eq!(snapshot.report.scope, "disk_only");
        assert!(!snapshot.report.explorer_accessed);
        assert!(!snapshot.report.network_accessed);
        assert!(!snapshot.report.loaded_modules_checked);
        assert!(!snapshot.report.runtime_topology_checked);
        assert!(snapshot.os.build > 0);
        assert_eq!(snapshot.report.os_build, Some(snapshot.os.build));
        assert_eq!(snapshot.report.modules.len(), 3);
        let expected = serde_json::to_value(&snapshot.report).unwrap();
        let timestamp = serde_json::to_value(snapshot.checked_at).unwrap();
        let mut exports = vec![];
        for _ in 0..2 {
            app.command(NAV + compatibility::PAGE as u16);
            assert!(
                !app.compatibility.busy,
                "returning to the page must retain the completed scan"
            );
            assert!(window_text(app.field(955)).contains("上次检查"));
            app.command(compatibility::EXPORT);
            assert!(app.compatibility.export_busy);
            assert_eq!(IsWindowEnabled(app.field(compatibility::EXPORT)), 0);
            app.command(NAV + 4);
            let waiting_page = app.page_host;
            receive_worker(&mut app, true);
            assert!(!app.compatibility.export_busy);
            assert!(app.compatibility.export_error.is_none());
            assert_eq!(app.page, 4);
            assert_eq!(app.page_host, waiting_page);
            assert!(std::sync::Arc::ptr_eq(
                app.compatibility.snapshot.as_ref().unwrap(),
                &snapshot
            ));
            let path = app.compatibility.export_path.clone().unwrap();
            let resolved = std::fs::canonicalize(&path).unwrap();
            assert_eq!(
                resolved.parent(),
                Some(profile.directory.join("reports").as_path())
            );
            assert_eq!(
                path.extension().and_then(|part| part.to_str()),
                Some("json")
            );
            let bytes = std::fs::read(&path).unwrap();
            let report: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(report["kind"], "litetray_compatibility_check");
            assert_eq!(report["checked_at"], timestamp);
            assert_eq!(report["compatibility"], expected);
            assert_eq!(report["os"], serde_json::to_value(&snapshot.os).unwrap());
            assert_eq!(
                report["supported_profiles"],
                serde_json::to_value(&snapshot.supported_profiles).unwrap()
            );
            exports.push((path, bytes));
        }
        assert_ne!(exports[0].0, exports[1].0);
        assert_eq!(std::fs::read(&exports[0].0).unwrap(), exports[0].1);
        assert_eq!(
            std::fs::read_dir(profile.directory.join("reports"))
                .unwrap()
                .count(),
            2
        );
        assert!(!profile.directory.join("config.json").exists());
        assert!(!profile.directory.join("taskbar-events.log").exists());
        assert_eq!(serde_json::to_value(&app.saved).unwrap(), saved);
        assert_eq!(serde_json::to_value(&app.draft).unwrap(), draft);
        assert_eq!(IsWindowVisible(app.hwnd), 0);
        assert!(app.taskbar.is_none() && app.preview.is_none());
        assert_external_foreground();
        assert!(started.elapsed() < Duration::from_secs(15));
        DestroyWindow(app.hwnd);
        app.release_resources();
        drop(app);
        let directory = profile.directory.clone();
        drop(profile);
        assert!(!directory.exists(), "temporary E2E profile was not removed");
    });
}

#[test]
fn compatibility_details_remain_reachable_when_toggled_after_scrolling() {
    on_isolated_desktop(|| unsafe {
        for dark in [false, true] {
            let mut app = app_for_check(
                dark,
                96,
                &std::env::temp_dir().join("litetray-compatibility-scroll-unused.json"),
            );
            SetWindowPos(
                app.hwnd,
                null_mut(),
                0,
                0,
                app.scale(1060),
                app.scale(820),
                SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER,
            );
            app.page = compatibility::PAGE;
            app.render();
            let page = app.page_host;
            let scroll = || {
                let mut info = SCROLLINFO {
                    cbSize: size_of::<SCROLLINFO>() as u32,
                    fMask: SIF_ALL,
                    ..std::mem::zeroed()
                };
                assert_ne!(GetScrollInfo(page, SB_VERT, &mut info), 0);
                info
            };
            let rect = |child| {
                let mut bounds: RECT = std::mem::zeroed();
                GetWindowRect(child, &mut bounds);
                MapWindowPoints(null_mut(), page, &mut bounds as *mut _ as *mut POINT, 2);
                bounds
            };
            let details = app.field(972);
            let original = rect(details);
            let collapsed_range = scroll().nMax;
            assert_eq!(GetWindowLongW(details, GWL_STYLE) as u32 & WS_VISIBLE, 0);
            for _ in 0..3 {
                SendMessageW(page, WM_VSCROLL, SB_BOTTOM as usize, 0);
                let before = scroll();
                assert_eq!(
                    before.nPos, 0,
                    "collapsed results must fit without scrolling"
                );
                assert_eq!(rect(details).top + before.nPos, original.top);
                app.command(compatibility::DETAILS);
                assert_ne!(GetWindowLongW(details, GWL_STYLE) as u32 & WS_VISIBLE, 0);
                assert!(scroll().nMax > collapsed_range);
                assert!(scroll().nPos > 0, "opening details must reveal the report");
                SendMessageW(page, WM_VSCROLL, SB_BOTTOM as usize, 0);
                let expanded = scroll();
                let visible = rect(details);
                let mut viewport: RECT = std::mem::zeroed();
                GetClientRect(page, &mut viewport);
                assert!(visible.top >= 0, "details start cannot be reached");
                assert!(
                    visible.bottom <= viewport.bottom,
                    "details end cannot be reached"
                );
                assert_eq!(visible.top + expanded.nPos, original.top);
                page::finish(page);
                assert_eq!(
                    scroll().nMax,
                    expanded.nMax,
                    "range changed without content changes"
                );
                app.command(compatibility::DETAILS);
                assert_eq!(GetWindowLongW(details, GWL_STYLE) as u32 & WS_VISIBLE, 0);
                assert_eq!(scroll().nMax, collapsed_range);
                assert_eq!(rect(details).top + scroll().nPos, original.top);
                SendMessageW(page, WM_VSCROLL, SB_TOP as usize, 0);
                assert_eq!(scroll().nPos, 0);
                assert_eq!(rect(details).top, original.top);
                assert!(!app.compatibility.busy);
            }
            assert_eq!(IsWindowVisible(app.hwnd), 0);
            assert_external_foreground();
            DestroyWindow(app.hwnd);
            app.release_resources();
        }
    });
}

#[test]
fn language_choice_persists_rebuilds_labels_and_preserves_user_text() {
    on_isolated_desktop(|| unsafe {
        let path =
            std::env::temp_dir().join(format!("litetray-language-{}.json", std::process::id()));
        let mut app = app_for_check(false, 96, &path.with_extension("agenda"));
        app.page = 1;
        app.render();
        let template = "%time% · 保存设置 · 我的时钟";
        set_text(app.field(201), template);
        app.command(NAV + 4);
        SendMessageW(app.field(settings::LANGUAGE), CB_SETCURSEL, 2, 0);
        app.collect_page().unwrap();
        config::save(&path, &app.draft).unwrap();
        app.saved = config::load(&path).unwrap();
        assert_eq!(app.saved.language, Language::En);
        app.recreate_resources();
        app.render();
        assert_eq!(window_text(app.field(SAVE)), "Save settings");
        assert_eq!(window_text(app.field(NAV + 1)), "Clock content");
        assert_eq!(window_text(app.field(901)), "ChronoTray");
        assert_eq!(window_text(app.field(settings::main_id(4))), "Settings");
        assert_ne!(settings::main_id(4), settings::main_id(5));
        assert_eq!(window_text(app.field(settings::main_id(5))), "About");
        assert_eq!(window_text(app.field(NAV + 4)), "General");
        assert_ne!(
            GetWindowLongW(app.field(901), GWL_STYLE) as u32 & 0x80,
            0,
            "literal ampersands must not become mnemonic prefixes"
        );
        app.command(NAV + 1);
        assert_eq!(
            app.text(201),
            template,
            "user template must never be translated"
        );
        app.command(NAV + 7);
        app.collect_page().unwrap();
        assert!(app.draft.clock.top_style.font_family.is_none());
        assert!(app.draft.clock.top_style.font_size.is_none());
        let mut untranslated = std::collections::BTreeSet::new();
        for page in [1, 2, 3, 4, 5, 6, 7, 10, 11] {
            app.command(NAV + page);
            for &child in &app.children {
                let mut class = [0u16; 32];
                let n = GetClassNameW(child, class.as_mut_ptr(), 32).max(0) as usize;
                let class = String::from_utf16_lossy(&class[..n]);
                if (class.eq_ignore_ascii_case("static") || class.eq_ignore_ascii_case("button"))
                    && GetDlgCtrlID(child) != STATUS as i32
                {
                    let label = window_text(child);
                    if label
                        .chars()
                        .any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
                    {
                        untranslated.insert(label);
                    }
                }
            }
        }
        app.command(NAV + 4);
        SendMessageW(app.field(settings::LANGUAGE), CB_SETCURSEL, 1, 0);
        app.collect_page().unwrap();
        app.saved = app.draft.clone();
        app.recreate_resources();
        app.render();
        assert_eq!(window_text(app.field(SAVE)), "保存设置");
        assert_eq!(app.saved.clock.top_line, template);
        DestroyWindow(app.hwnd);
        app.release_resources();
        std::fs::remove_file(path).unwrap();
        assert!(
            untranslated.is_empty(),
            "untranslated settings labels: {untranslated:#?}"
        );
    });
}

unsafe fn audit_timers(popup: HWND, tag: &str, failures: &mut Vec<String>) {
    unsafe {
        let calendar = GetDlgItem(popup, dashboard::ID as i32);
        SendMessageW(GetDlgItem(calendar, 1104), BM_CLICK, 0, 0);
        let timer = panel::timer(popup);
        assert!(!timer.is_null());
        for tab in [4300, 4301] {
            SendMessageW(GetDlgItem(timer, tab), BM_CLICK, 0, 0);
            audit_native_layout(popup, &format!("{tag} timer {tab}"), failures);
        }
        SendMessageW(popup, WM_KEYDOWN, VK_ESCAPE as usize, 0);
        assert!(panel::timer(popup).is_null());
    }
}
pub(super) fn organizer_actions(page: usize) -> &'static [usize] {
    match page {
        6 => &[4300, 4201, 4303, 4302],
        8 => &[4201],
        _ => &[],
    }
}
#[test]
fn english_pages_and_timer_tabs_fit_native_controls() {
    on_isolated_desktop(|| unsafe {
        let mut failures = vec![];
        for (dark, code) in [(false, false), (true, false), (true, true)] {
            let mut app = app_for_check(
                dark,
                96,
                &std::env::temp_dir().join("litetray-english-layout-agenda.json"),
            );
            app.saved.language = Language::En;
            app.draft.language = Language::En;
            if code {
                app.saved.interface.skin = config::Skin::Code;
                app.saved.interface.navigation = config::Navigation::Top;
                app.saved.interface.calendar_layout = config::CalendarLayout::Stacked;
                app.draft.interface = app.saved.interface.clone();
            }
            app.recreate_resources();
            SetWindowPos(
                app.hwnd,
                null_mut(),
                0,
                0,
                app.scale(1060),
                app.scale(820),
                SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER,
            );
            for page in 1..PAGES.len() {
                app.page = page;
                app.render();
                audit_native_layout(
                    app.hwnd,
                    &format!("English dark={dark} code={code} page={page}"),
                    &mut failures,
                );
                if page == 6 {
                    for &tab in organizer_actions(page).iter().filter(|&&tab| tab > 4300) {
                        SendMessageW(app.field(agenda::ID), WM_COMMAND, tab, 0);
                        audit_native_layout(
                            app.hwnd,
                            &format!("English dark={dark} code={code} timer={tab}"),
                            &mut failures,
                        );
                    }
                }
            }
            app.prewarm_panels();
            for &popup in &app.panel_cache {
                let calendar = GetDlgItem(popup, dashboard::ID as i32);
                audit_timers(popup, "English", &mut failures);
                SendMessageW(calendar, WM_COMMAND, 1103, 0);
                let editor = GetDlgItem(calendar, quick_agenda::ID as i32);
                for kind in 0..6 {
                    SendMessageW(editor, WM_COMMAND, 4600 + kind, 0);
                    assert!(window_text(GetDlgItem(editor, 4620)).starts_with("Save "));
                    audit_native_layout(
                        popup,
                        &format!("English dark={dark} editor={kind}"),
                        &mut failures,
                    );
                }
            }
            app.close_panel();
            DestroyWindow(app.hwnd);
            app.release_resources();
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    });
}

#[test]
fn settings_disclosures_reflow_without_drift_or_overlap() {
    on_isolated_desktop(|| unsafe {
        let mut failures = vec![];
        for code in [false, true] {
            let mut app = app_for_check(
                code,
                96,
                &std::env::temp_dir().join("litetray-disclosures-unused.json"),
            );
            if code {
                app.saved.language = Language::En;
                app.saved.interface.skin = config::Skin::Code;
                app.saved.interface.navigation = config::Navigation::Top;
                app.draft = app.saved.clone();
                app.recreate_resources();
            }
            SetWindowPos(
                app.hwnd,
                null_mut(),
                0,
                0,
                app.scale(1060),
                app.scale(820),
                SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER,
            );
            for (page, tail) in [(1, 209), (3, settings::CREDENTIALS), (4, EXIT)] {
                app.page = page;
                app.render();
                let initial = widgets::field_box(app.field(tail), app.page_host).top;
                for open in [true, false, true, false] {
                    match page {
                        4 => {
                            SendMessageW(
                                app.field(proxy_settings::MODE),
                                CB_SETCURSEL,
                                if open { 2 } else { 0 },
                                0,
                            );
                            app.sync_proxy_controls();
                        }
                        3 => {
                            app.command(settings::CREDENTIALS);
                        }
                        _ => {
                            app.command(settings::FORMAT_HELP);
                        }
                    }
                    if open {
                        if page == 1 {
                            assert_eq!(
                                GetWindowLongW(app.page_host, GWL_STYLE) as u32 & WS_VSCROLL,
                                0,
                                "clock help should fit at minimum size, code={code}"
                            );
                        }
                        if page == 3 {
                            let mut viewport = RECT::default();
                            GetClientRect(app.page_host, &mut viewport);
                            assert!(
                                widgets::field_box(app.field(416), app.page_host).bottom
                                    <= viewport.bottom,
                                "expanding keys must reveal the host input, code={code}"
                            );
                        } else {
                            assert!(
                                widgets::field_box(app.field(tail), app.page_host).top > initial
                            );
                        }
                        SendMessageW(app.page_host, WM_VSCROLL, SB_BOTTOM as usize, 0);
                    } else {
                        assert_eq!(
                            widgets::field_box(app.field(tail), app.page_host).top,
                            initial
                        );
                    }
                    audit_native_layout(
                        app.hwnd,
                        &format!("disclosure page={page} code={code} open={open}"),
                        &mut failures,
                    );
                }
            }
            DestroyWindow(app.hwnd);
            app.release_resources();
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    });
}

#[test]
fn settings_pages_fit_the_minimum_window_without_outer_scrollbars() {
    on_isolated_desktop(|| unsafe {
        let mut app = app_for_check(
            false,
            96,
            &std::env::temp_dir().join("litetray-settings-fit-unused.json"),
        );
        SetWindowPos(
            app.hwnd,
            null_mut(),
            0,
            0,
            app.scale(1060),
            app.scale(820),
            SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER,
        );
        let mut failures = vec![];
        for page in [
            1,
            2,
            3,
            4,
            5,
            6,
            7,
            appearance_settings::PAGE,
            settings::PANEL,
        ] {
            app.page = page;
            app.render();
            let mut bounds: RECT = std::mem::zeroed();
            GetClientRect(app.page_host, &mut bounds);
            if GetWindowLongW(app.page_host, GWL_STYLE) as u32 & WS_VSCROLL != 0 {
                failures.push(format!(
                    "{}: outer scrollbar, viewport={}",
                    PAGES[page], bounds.bottom
                ));
            }
            let mut child = GetWindow(app.page_host, GW_CHILD);
            while !child.is_null() {
                if GetWindowLongW(child, GWL_STYLE) as u32 & WS_VISIBLE != 0 {
                    let mut r: RECT = std::mem::zeroed();
                    GetWindowRect(child, &mut r);
                    MapWindowPoints(null_mut(), app.page_host, &mut r as *mut _ as *mut POINT, 2);
                    if r.bottom > bounds.bottom || r.top < 0 || r.left < 0 || r.right > bounds.right
                    {
                        failures.push(format!(
                            "{}: control {} [{},{},{},{}] outside {}x{}",
                            PAGES[page],
                            GetDlgCtrlID(child),
                            r.left,
                            r.top,
                            r.right,
                            r.bottom,
                            bounds.right,
                            bounds.bottom
                        ));
                    }
                }
                child = GetWindow(child, GW_HWNDNEXT);
            }
        }
        DestroyWindow(app.hwnd);
        app.release_resources();
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    });
}

#[test]
fn ui_audit_text_and_geometry_across_pages_and_timer_tabs() {
    on_isolated_desktop(|| unsafe {
        let mut failures = vec![];
        for context in [
            DPI_AWARENESS_CONTEXT_UNAWARE,
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        ] {
            let previous = SetThreadDpiAwarenessContext(context);
            for dark in [false, true] {
                let mut app = app_for_check(
                    dark,
                    96,
                    &std::env::temp_dir().join("litetray-deep-ui-unused.json"),
                );
                app.draft.clock.top_color = "#AABBCC".into();
                app.draft.clock.bottom_color = "#112233".into();
                for (width, height) in [(1060, 820), (1120, 920)] {
                    SetWindowPos(
                        app.hwnd,
                        null_mut(),
                        0,
                        0,
                        app.scale(width),
                        app.scale(height),
                        SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER,
                    );
                    for (page, name) in PAGES.iter().enumerate().skip(1) {
                        app.page = page;
                        app.render();
                        let tag = format!("{} {width}x{height} dpi={} dark={dark}", name, app.dpi);
                        if page != compatibility::PAGE
                            && GetWindowLongW(app.page_host, GWL_STYLE) as u32 & WS_VSCROLL != 0
                        {
                            failures.push(format!("{tag}: unnecessary outer scrollbar"));
                        }
                        audit_native_layout(app.hwnd, &tag, &mut failures);
                        if matches!(page, 6 | 8 | 9) {
                            for &tab in organizer_actions(page) {
                                let view = app.field(agenda::ID);
                                SendMessageW(view, WM_COMMAND, tab, 0);
                                audit_native_layout(
                                    app.hwnd,
                                    &format!("{tag} tab={tab}"),
                                    &mut failures,
                                );
                            }
                        }
                    }
                    app.prewarm_panels();
                    for &popup in &app.panel_cache {
                        let calendar = GetDlgItem(popup, dashboard::ID as i32);
                        let tag = format!("flyout dpi={} dark={dark}", GetDpiForWindow(popup));
                        audit_native_layout(popup, &tag, &mut failures);
                        audit_timers(popup, &tag, &mut failures);
                        SendMessageW(calendar, WM_COMMAND, 1103, 0);
                        let editor = GetDlgItem(calendar, quick_agenda::ID as i32);
                        for kind in 0..6 {
                            SendMessageW(editor, WM_COMMAND, 4600 + kind, 0);
                            audit_native_layout(
                                popup,
                                &format!("{tag} editor kind={kind}"),
                                &mut failures,
                            );
                        }
                    }
                    app.close_panel();
                }
                DestroyWindow(app.hwnd);
                app.release_resources();
            }
            SetThreadDpiAwarenessContext(previous);
        }
        failures.sort();
        failures.dedup();
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    });
}

pub(super) unsafe fn audit_native_layout(parent: HWND, tag: &str, failures: &mut Vec<String>) {
    unsafe {
        let mut bounds: RECT = std::mem::zeroed();
        GetClientRect(parent, &mut bounds);
        let mut siblings: Vec<(i32, String, RECT)> = vec![];
        let mut parent_class = [0u16; 128];
        let parent_len = GetClassNameW(parent, parent_class.as_mut_ptr(), 128) as usize;
        let parent_class = String::from_utf16_lossy(&parent_class[..parent_len]);
        let scrolling_page = parent_class == "LiteTray.Page.1"
            && GetWindowLongW(parent, GWL_STYLE) as u32 & WS_VSCROLL != 0;
        let mut scroll = SCROLLINFO {
            cbSize: size_of::<SCROLLINFO>() as u32,
            fMask: SIF_ALL,
            ..std::mem::zeroed()
        };
        if scrolling_page {
            GetScrollInfo(parent, SB_VERT, &mut scroll);
        }
        let mut child = GetWindow(parent, GW_CHILD);
        while !child.is_null() {
            let style = GetWindowLongW(child, GWL_STYLE) as u32;
            if style & WS_VISIBLE != 0 {
                let mut r: RECT = std::mem::zeroed();
                GetWindowRect(child, &mut r);
                MapWindowPoints(null_mut(), parent, &mut r as *mut _ as *mut POINT, 2);
                let mut class = [0u16; 128];
                let len = GetClassNameW(child, class.as_mut_ptr(), 128) as usize;
                let class = String::from_utf16_lossy(&class[..len]);
                let text = window_text(child);
                let id = GetDlgCtrlID(child);
                if !class.starts_with("LiteTray.") {
                    for (other_id, other_text, other_rect) in &siblings {
                        let overlap_w = r.right.min(other_rect.right) - r.left.max(other_rect.left);
                        let overlap_h = r.bottom.min(other_rect.bottom) - r.top.max(other_rect.top);
                        let empty_overlay = (id == 4000 && matches!(*other_id, 4005 | 4131))
                            || (*other_id == 4000 && matches!(id, 4005 | 4131));
                        if overlap_w > 0 && overlap_h > 0 && !empty_overlay {
                            failures.push(format!("{tag}: overlap {id} '{text}' / {other_id} '{other_text}' {overlap_w}x{overlap_h}"));
                        }
                    }
                    siblings.push((id, text.clone(), r));
                }
                let preview = id == widgets::PREVIEW as i32;
                let outside_vertical = if scrolling_page {
                    r.top + scroll.nPos < -1 || r.bottom + scroll.nPos > scroll.nMax + 2
                } else {
                    r.top < -1 || r.bottom > bounds.bottom + 1
                };
                if r.left < -1 || r.right > bounds.right + 1 || outside_vertical {
                    failures.push(format!(
                        "{tag}: {class}/{id} [{},{},{},{}] outside {}x{}",
                        r.left, r.top, r.right, r.bottom, bounds.right, bounds.bottom
                    ));
                }
                // Owner-drawn calendar and caption buttons use accessible names
                // that are longer than their glyphs. Measure normal controls.
                let custom_calendar = parent_class == "LiteTray.Dashboard.2"
                    || parent_class == "LiteTray.QuickAgenda.1" && id == 4622;
                let caption_glyph = (i32::from(CAPTION)..i32::from(CAPTION) + 3).contains(&id);
                let reorder_glyph =
                    (i32::from(panel_settings::UP)..i32::from(panel_settings::RESET)).contains(&id)
                        && style & 0xf == BS_OWNERDRAW as u32;
                let reorder_glyph = reorder_glyph
                    || (i32::from(panel_settings::GRIP)..i32::from(panel_settings::GRIP) + 6)
                        .contains(&id)
                        && style & 0xf == BS_OWNERDRAW as u32;
                let add_entry = parent_class == "LiteTray.Organizer.1"
                    && matches!(id, 4001 | 4105 | 4107)
                    && style & 0xf == BS_OWNERDRAW as u32;
                if reorder_glyph || add_entry {
                    let mut client = RECT::default();
                    GetClientRect(child, &mut client);
                    let min = interface::layout_dpi(GetDpiForWindow(child).max(96)) as i32
                        * if add_entry { 32 } else { 16 }
                        / 96;
                    assert!(
                        !text.is_empty() && client.right >= min && client.bottom >= min,
                        "{tag}: missing or clipped icon {id}"
                    );
                }
                let is_static = class.eq_ignore_ascii_case("static") && !preview;
                let is_button = class.eq_ignore_ascii_case("button")
                    && !custom_calendar
                    && !caption_glyph
                    && !reorder_glyph
                    && !add_entry;
                let is_combo = class.eq_ignore_ascii_case("combobox");
                let color_edit = class.eq_ignore_ascii_case("edit") && matches!(id, 801 | 802);
                if class.eq_ignore_ascii_case("edit")
                    && text.is_empty()
                    && style & ES_MULTILINE as u32 != 0
                    && style & WS_VSCROLL != 0
                {
                    failures.push(format!(
                        "{tag}: empty multiline field {id} has an unnecessary scrollbar"
                    ));
                }
                if (is_static || is_button || is_combo || color_edit) && !text.is_empty() {
                    let dc = GetDC(child);
                    let font = SendMessageW(child, WM_GETFONT, 0, 0) as HGDIOBJ;
                    let old = SelectObject(dc, font);
                    let mut client: RECT = std::mem::zeroed();
                    GetClientRect(child, &mut client);
                    let scale = GetDpiForWindow(child).max(96) as i32;
                    let padding =
                        if parent_class == "LiteTray.QuickAgenda.1" && (4600..4606).contains(&id) {
                            8
                        } else if is_combo {
                            40
                        } else if color_edit {
                            20
                        } else if is_button {
                            if settings::is_tab(id as u16) {
                                8
                            } else if settings::main_icon(id as u16).is_some() {
                                if interface::top_navigation() { 31 } else { 8 }
                            } else {
                                20
                            }
                        } else {
                            0
                        };
                    let available = client.right - padding * scale / 96;
                    let mut measured = design::rect(0, 0, available.max(1), 0);
                    let mut value = if is_button && settings::is_tab(id as u16) {
                        wide(settings::tab_label(id as u16))
                    } else {
                        wide(&text)
                    };
                    DrawTextW(
                        dc,
                        value.as_mut_ptr(),
                        (value.len() - 1) as i32,
                        &mut measured,
                        DT_CALCRECT
                            | DT_NOPREFIX
                            | if is_static {
                                DT_WORDBREAK
                            } else {
                                DT_SINGLELINE
                            },
                    );
                    SelectObject(dc, old);
                    ReleaseDC(child, dc);
                    if measured.bottom > client.bottom + 1
                        || (!is_static && measured.right > available + 1)
                    {
                        failures.push(format!(
                            "{tag}: clipped {class}/{id} '{text}': text {}x{}, available {}x{}",
                            measured.right, measured.bottom, available, client.bottom
                        ));
                    }
                }
                if class.starts_with("LiteTray.") {
                    audit_native_layout(child, tag, failures);
                }
            }
            child = GetWindow(child, GW_HWNDNEXT);
        }
    }
}

#[test]
fn ui_audit_maximum_clock_font_is_not_clipped_in_preview() {
    on_isolated_desktop(|| unsafe {
        let mut app = app_for_check(
            false,
            96,
            &std::env::temp_dir().join("litetray-large-clock-ui-unused.json"),
        );
        app.page = 7;
        app.draft.clock.top_style.font_size = Some(32);
        app.draft.clock.bottom_style.font_size = Some(32);
        app.render();
        let (available, heights) = widgets::preview_line_heights(app.field(widgets::PREVIEW));
        DestroyWindow(app.hwnd);
        app.release_resources();
        assert!(
            heights.iter().all(|&height| height <= available),
            "large clock preview clips text: line heights={heights:?}, available={available}"
        );
    });
}

#[test]
fn ui_audit_long_content_stays_inside_fields_and_messages_remain_readable() {
    on_isolated_desktop(|| unsafe {
        let mut app = app_for_check(
            false,
            96,
            &std::env::temp_dir().join("litetray-long-content-unused.json"),
        );
        SetWindowPos(
            app.hwnd,
            null_mut(),
            0,
            0,
            app.scale(1060),
            app.scale(820),
            SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER,
        );
        app.page = 7;
        app.render();
        let note = "包含多行文字的悬停提示\r\n".repeat(30);
        set_text(app.field(804), &note);
        assert_ne!(
            GetWindowLongW(app.field(804), GWL_STYLE) as u32 & WS_VSCROLL,
            0
        );
        app.command(NAV + 5);
        app.update = Some(Ok(UpdateStatus::RepositoryUnavailable(
            "暂时无法公开访问此仓库，请核对仓库名称。开发中的私有仓库会返回此状态；转为公开后即可直接检查更新，无需密钥。".into(),
        )));
        app.render();
        let mut failures = vec![];
        audit_native_layout(app.hwnd, "long update message", &mut failures);
        app.command(NAV + 7);
        assert_eq!(app.text(804), note);
        assert_eq!(
            GetWindowLongW(app.page_host, GWL_STYLE) as u32 & WS_VSCROLL,
            0
        );
        app.command(NAV + 8);
        let view = app.field(agenda::ID);
        let field = GetDlgItem(view, 4016);
        set_text(field, &"很长的日程备注\r\n".repeat(100));
        assert_ne!(GetWindowLongW(field, GWL_STYLE) as u32 & WS_VSCROLL, 0);
        assert_eq!(
            GetWindowLongW(app.page_host, GWL_STYLE) as u32 & WS_VSCROLL,
            0
        );
        audit_native_layout(app.hwnd, "long agenda note", &mut failures);
        app.command(NAV + 3);
        app.draft.weather.providers = Provider::ALL.to_vec();
        app.render();
        let providers = app.field(404);
        SendMessageW(providers, LB_SETCURSEL, 4, 0);
        assert_eq!(SendMessageW(providers, LB_GETCURSEL, 0, 0), 4);
        assert_eq!(SendMessageW(providers, LB_GETCOUNT, 0, 0), 5);
        assert_eq!(
            GetWindowLongW(app.page_host, GWL_STYLE) as u32 & WS_VSCROLL,
            0
        );
        audit_native_layout(app.hwnd, "five weather providers", &mut failures);
        DestroyWindow(app.hwnd);
        app.release_resources();
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    });
}

#[test]
fn ui_audit_font_dropdown_fits_installed_names() {
    on_isolated_desktop(|| unsafe {
        let mut app = app_for_check(
            false,
            96,
            &std::env::temp_dir().join("litetray-font-width-unused.json"),
        );
        app.page = 7;
        app.render();
        let mut failures = vec![];
        for id in [806, 809] {
            let field = app.field(id);
            let width = SendMessageW(field, CB_GETDROPPEDWIDTH, 0, 0) as i32;
            let dc = GetDC(field);
            let old = SelectObject(dc, SendMessageW(field, WM_GETFONT, 0, 0) as HGDIOBJ);
            for name in widgets::fonts() {
                let name_w = wide(name);
                let mut extent: SIZE = std::mem::zeroed();
                GetTextExtentPoint32W(dc, name_w.as_ptr(), (name_w.len() - 1) as i32, &mut extent);
                if extent.cx + app.scale(32) > width {
                    failures.push(format!(
                        "font {name}: needs {}, dropdown={width}",
                        extent.cx + app.scale(32)
                    ));
                }
            }
            SelectObject(dc, old);
            ReleaseDC(field, dc);
        }
        DestroyWindow(app.hwnd);
        app.release_resources();
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    });
}

#[test]
fn ui_audit_keyboard_tabs_only_visit_active_page_and_native_choices_work() {
    on_isolated_desktop(|| unsafe {
        let mut app = app_for_check(
            false,
            96,
            &std::env::temp_dir().join("litetray-keyboard-ui-unused.json"),
        );
        app.page = 1;
        app.render();
        app.command(NAV + 7);
        app.command(NAV + 1);
        ShowWindow(app.hwnd, SW_SHOWNOACTIVATE);
        for page in [7, 1, 3, 5, 8, 9, 7, 1] {
            app.command(NAV + page);
            let mut visited = std::collections::HashSet::new();
            let mut next = GetNextDlgTabItem(app.hwnd, null_mut(), 0);
            while !next.is_null() && visited.insert(next as usize) {
                assert_ne!(IsWindowVisible(next), 0, "Tab reached hidden page {page}");
                assert_ne!(
                    IsWindowEnabled(next),
                    0,
                    "Tab reached disabled control {page}"
                );
                assert!(
                    !app.settings_cache
                        .iter()
                        .any(|cache| IsChild(cache.window, next) != 0),
                    "Tab reached cached inactive controls"
                );
                next = GetNextDlgTabItem(app.hwnd, next, 0);
            }
            assert!(!visited.is_empty());
            for (&id, &field) in &app.fields {
                if IsWindowVisible(field) != 0
                    && IsWindowEnabled(field) != 0
                    && GetWindowLongW(field, GWL_STYLE) as u32 & WS_TABSTOP != 0
                {
                    assert!(
                        visited.contains(&(field as usize)),
                        "visible control {id} on page {page} missing from Tab order"
                    );
                }
            }
        }
        app.command(NAV + 7);
        let font = app.field(205);
        let selected = SendMessageW(font, CB_GETCURSEL, 0, 0);
        SendMessageW(font, WM_KEYDOWN, VK_HOME as usize, 0);
        SendMessageW(font, WM_KEYDOWN, VK_DOWN as usize, 0);
        assert_eq!(SendMessageW(font, CB_GETCURSEL, 0, 0), 1);
        SendMessageW(font, CB_SETCURSEL, selected as usize, 0);
        SendMessageW(font, CB_SHOWDROPDOWN, 1, 0);
        let mut info: COMBOBOXINFO = std::mem::zeroed();
        info.cbSize = size_of::<COMBOBOXINFO>() as u32;
        assert_ne!(GetComboBoxInfo(font, &mut info), 0);
        assert_ne!(IsWindowVisible(info.hwndList), 0);
        assert!(SendMessageW(font, CB_GETCOUNT, 0, 0) > 1);
        SendMessageW(font, CB_SHOWDROPDOWN, 0, 0);
        DestroyWindow(app.hwnd);
        app.release_resources();
        RoUninitialize();
    });
}

#[test]
fn settings_cached_pages_preserve_edits_and_invalidate_after_presets_theme_and_resize() {
    on_isolated_desktop(|| unsafe {
        let mut app = app_for_check(
            false,
            96,
            &std::env::temp_dir().join("litetray-cached-settings-unused.json"),
        );
        app.page = 1;
        app.render();
        app.command(NAV + 7);
        let style = app.page_host;
        app.command(NAV + 1);
        let clock = app.page_host;
        app.command(NAV + 7);
        assert_eq!(
            app.page_host, style,
            "unchanged style page must reuse native controls"
        );
        app.command(NAV + 1);
        assert_eq!(
            app.page_host, clock,
            "unchanged clock page must reuse native controls"
        );
        set_text(app.field(201), "%time% · 保留草稿");
        app.command(NAV + 7);
        set_text(app.field(804), "悬停说明\r\n第二行");
        app.command(NAV + 1);
        assert_eq!(app.text(201), "%time% · 保留草稿");
        app.command(NAV + 7);
        assert_eq!(app.text(804), "悬停说明\r\n第二行");
        app.command(NAV + 5);
        app.command(NAV + 7);
        assert_eq!(app.text(804), "悬停说明\r\n第二行");
        app.command(settings::PRESET + 1);
        app.command(NAV + 1);
        assert_eq!(app.text(201), settings::PRESETS[1].1);
        assert_eq!(app.text(202), settings::PRESETS[1].2);
        app.command(NAV + 7);
        app.command(NAV + 1);
        assert!(!app.settings_cache.is_empty());
        app.saved.appearance = Appearance::Dark;
        app.draft.appearance = Appearance::Dark;
        app.recreate_resources();
        assert!(
            app.settings_cache.is_empty(),
            "theme changes must discard old native resources"
        );
        app.render();
        app.command(NAV + 7);
        assert!(!GetPropW(app.field(806), wide("LiteTray.ControlDark").as_ptr()).is_null());
        // A hosted runner's small desktop can clamp the fixture's initial
        // dimensions to the old fixed resize target. Resize relative to the
        // actual native window, and prove the client area really changed.
        let mut before: RECT = std::mem::zeroed();
        let mut outer: RECT = std::mem::zeroed();
        GetClientRect(app.hwnd, &mut before);
        GetWindowRect(app.hwnd, &mut outer);
        SetWindowPos(
            app.hwnd,
            null_mut(),
            0,
            0,
            outer.right - outer.left + app.scale(64),
            outer.bottom - outer.top + app.scale(48),
            SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSENDCHANGING,
        );
        let mut after: RECT = std::mem::zeroed();
        GetClientRect(app.hwnd, &mut after);
        assert_ne!(
            (before.right, before.bottom),
            (after.right, after.bottom),
            "resize fixture must change the native client area"
        );
        app.render();
        assert!(
            app.settings_cache.is_empty(),
            "resize must invalidate other page layouts"
        );
        app.command(NAV + 1);
        assert_eq!(app.text(201), settings::PRESETS[1].1);
        assert!(app.settings_cache.len() <= 2);
        DestroyWindow(app.hwnd);
        app.release_resources();
    });
}

#[test]
fn settings_font_pickers_add_installed_names_on_first_use() {
    on_isolated_desktop(|| unsafe {
        let mut app = app_for_check(
            false,
            96,
            &std::env::temp_dir().join("litetray-font-list-unused.json"),
        );
        let installed = widgets::fonts();
        let missing = "ChronoTray 未安装的字体";
        app.draft.clock.top_style.font_family = Some(missing.into());
        app.page = 7;
        app.render();
        for id in [205, 806, 809] {
            assert!(
                widgets::font_list_pending(app.field(id)),
                "building a page must not insert every installed font into picker {id}"
            );
        }
        // Showing and collecting the current choices needs no font list.
        assert_eq!(app.text(205), app.draft.clock.font_family);
        assert_eq!(app.text(806), missing);
        assert_eq!(app.text(809), "沿用公共字体");
        let before = serde_json::to_value(&app.draft).unwrap();
        app.collect_page().unwrap();
        assert_eq!(serde_json::to_value(&app.draft).unwrap(), before);
        assert!(widgets::font_list_pending(app.field(806)));

        // The keyboard works on a closed picker: the names arrive first.
        let line = app.field(806);
        SendMessageW(line, WM_KEYDOWN, VK_DOWN as usize, 0);
        assert!(!widgets::font_list_pending(line));
        assert_eq!(
            SendMessageW(line, CB_GETCOUNT, 0, 0),
            installed.len() as isize + 2,
            "inherit entry, the configured missing font, then installed fonts"
        );
        assert_eq!(SendMessageW(line, CB_GETCURSEL, 0, 0), 2);
        assert_eq!(app.text(806), installed[0]);
        SendMessageW(line, WM_KEYDOWN, VK_UP as usize, 0);
        assert_eq!(app.text(806), missing);
        SendMessageW(line, WM_KEYDOWN, VK_HOME as usize, 0);
        assert_eq!(app.text(806), "沿用公共字体");

        // Opening the list keeps the choice it showed while closed.
        let inherited = app.field(809);
        SendMessageW(inherited, CB_SHOWDROPDOWN, 1, 0);
        assert!(!widgets::font_list_pending(inherited));
        assert_eq!(
            SendMessageW(inherited, CB_GETCOUNT, 0, 0),
            installed.len() as isize + 1
        );
        assert_eq!(SendMessageW(inherited, CB_GETCURSEL, 0, 0), 0);
        SendMessageW(inherited, CB_SHOWDROPDOWN, 0, 0);
        let common = app.field(205);
        let family = app.draft.clock.font_family.clone();
        assert_eq!(
            SendMessageW(common, CB_GETCOUNT, 0, 0),
            installed.len() as isize + isize::from(!installed.contains(&family))
        );
        assert_eq!(app.text(205), family);
        app.collect_page().unwrap();
        assert_eq!(app.draft.clock.top_style.font_family, None);
        assert_eq!(app.draft.clock.bottom_style.font_family, None);
        assert_eq!(app.draft.clock.font_family, family);

        // The interface font follows the same rule and keeps its meaning of
        // "first entry follows the system".
        app.command(NAV + appearance_settings::PAGE as u16);
        let interface_font = app.field(appearance_settings::FONT);
        assert!(widgets::font_list_pending(interface_font));
        assert_eq!(app.collect_interface().unwrap().font_family, None);
        app.draft.interface.font_family = Some(installed[0].clone());
        app.render();
        let interface_font = app.field(appearance_settings::FONT);
        assert!(widgets::font_list_pending(interface_font));
        assert_eq!(
            app.collect_interface().unwrap().font_family.as_deref(),
            Some(installed[0].as_str())
        );
        assert_eq!(
            SendMessageW(interface_font, CB_GETCOUNT, 0, 0),
            installed.len() as isize + 1
        );
        assert_eq!(
            app.collect_interface().unwrap().font_family.as_deref(),
            Some(installed[0].as_str())
        );
        DestroyWindow(app.hwnd);
        app.release_resources();
    });
}

#[test]
fn settings_kept_pages_are_built_while_idle_and_survive_their_own_edits() {
    on_isolated_desktop(|| unsafe {
        let mut app = app_for_check(
            false,
            96,
            &std::env::temp_dir().join("litetray-kept-pages-unused.json"),
        );
        app.page = 2;
        app.render();
        assert!(
            !app.prebuild_settings_page() && app.settings_cache.is_empty(),
            "a hidden settings window builds nothing ahead of time"
        );
        ShowWindow(app.hwnd, SW_SHOWNOACTIVATE);
        UpdateWindow(app.hwnd);
        let shown = (app.page_host, app.children.len(), app.fields.len());
        let mut built = 0;
        while app.prebuild_settings_page() {
            built += 1;
            assert!(
                built <= settings::KEPT_PAGES.len(),
                "idle building must end"
            );
        }
        assert_eq!(built, settings::KEPT_PAGES.len());
        assert_eq!(
            (
                app.page,
                app.page_host,
                app.children.len(),
                app.fields.len()
            ),
            (2, shown.0, shown.1, shown.2),
            "building hidden pages must leave the shown page as it was"
        );
        assert!(!app.field(301).is_null());
        for id in [widgets::PREVIEW, dashboard::ID, agenda::ID] {
            assert!(
                app.field(id).is_null(),
                "control {id} of a hidden page must not be registered as shown"
            );
        }
        let kept = |app: &App, page: usize| {
            app.settings_cache
                .iter()
                .find(|kept| kept.key.page == page)
                .map(|kept| kept.window)
        };
        for page in settings::KEPT_PAGES {
            let window = kept(&app, page).unwrap();
            assert_eq!(IsWindowVisible(window), 0);
            let start = Instant::now();
            app.command(NAV + page as u16);
            RedrawWindow(
                app.hwnd,
                null(),
                null_mut(),
                RDW_UPDATENOW | RDW_ALLCHILDREN,
            );
            eprintln!(
                "first visit of prebuilt page {page}: {}us",
                start.elapsed().as_micros()
            );
            assert_eq!(
                app.page_host, window,
                "the first visit of page {page} must show the page built while idle"
            );
            assert_ne!(IsWindowVisible(window), 0);
        }
        assert!(!app.prebuild_settings_page(), "nothing is left to build");

        // The organizer views keep their own state while hidden, and catch
        // up with entries saved elsewhere when they are shown again.
        app.command(NAV + 8);
        let organizer_view = app.field(agenda::ID);
        let list = GetDlgItem(organizer_view, 4000);
        let listed = SendMessageW(list, LB_GETCOUNT, 0, 0);
        SetWindowTextW(
            GetDlgItem(organizer_view, 4010),
            wide("尚未保存的标题").as_ptr(),
        );
        app.command(NAV + 9);
        assert_ne!(app.field(agenda::ID), organizer_view);
        let mut entry = organizer::Entry::new(organizer::Kind::ALL[1], Local::now().date_naive());
        entry.title = "别处新增的事项".into();
        app.organizer.borrow_mut().data.put(entry).unwrap();
        app.command(NAV + 8);
        assert_eq!(
            app.field(agenda::ID),
            organizer_view,
            "the organizer view is shown again, not rebuilt"
        );
        assert_eq!(SendMessageW(list, LB_GETCOUNT, 0, 0), listed + 1);
        assert_eq!(
            window_text(GetDlgItem(organizer_view, 4010)),
            "尚未保存的标题"
        );
        app.command(NAV);
        assert_eq!(app.page, settings::PANEL);
        assert!(app.field(dashboard::ID).is_null());
        assert!(!app.prebuild_settings_page());

        // A page's own edits keep its controls, and reach the other pages'
        // previews without rebuilding them.
        app.command(NAV + 1);
        let clock = app.page_host;
        let style = kept(&app, 7).unwrap();
        for index in 0..settings::PRESETS.len() as u16 {
            let preset = app.field(settings::PRESET + index);
            assert!(GetPropW(preset, wide("LiteTray.Selected").as_ptr()).is_null());
        }
        set_text(app.field(201), settings::PRESETS[1].1);
        set_text(app.field(202), settings::PRESETS[1].2);
        app.command(NAV + 7);
        assert_eq!(
            app.page_host, style,
            "clock text edits must keep the style page"
        );
        let sample = widgets::preview_clock(app.field(widgets::PREVIEW));
        assert_eq!(sample.top_line, settings::PRESETS[1].1);
        assert_eq!(sample.bottom_line, settings::PRESETS[1].2);
        set_text(app.field(801), "#336699");
        app.command(NAV + 1);
        assert_eq!(app.page_host, clock, "a page's own edits must keep it");
        assert_eq!(app.text(201), settings::PRESETS[1].1);
        assert_eq!(
            widgets::preview_clock(app.field(widgets::PREVIEW)).top_color,
            "#336699"
        );
        for index in 0..settings::PRESETS.len() as u16 {
            let preset = app.field(settings::PRESET + index);
            assert_eq!(
                !GetPropW(preset, wide("LiteTray.Selected").as_ptr()).is_null(),
                index == 1,
                "preset {index} must follow the edited templates"
            );
        }
        app.command(NAV + 7);
        assert_eq!(app.page_host, style);
        assert_eq!(app.text(801), "#336699");
        app.command(NAV + 1);

        // A preset rewrites style settings from the clock page. The kept
        // style page is out of date: idle time replaces it before a visit.
        app.command(settings::PRESET + 2);
        assert_eq!(app.draft.clock.top_style.font_size, Some(14));
        assert!(app.prebuild_settings_page());
        let rebuilt = kept(&app, 7).unwrap();
        assert_eq!(IsWindow(style), 0, "the outdated style page is released");
        assert!(!app.prebuild_settings_page());
        app.command(NAV + 7);
        assert_eq!(app.page_host, rebuilt);
        assert_eq!(app.text(807), "14");
        assert_eq!(app.text(801), "");

        // Leaving a group hides its tabs and repaints both group entries;
        // the rest of the persistent shell keeps its pixels.
        UpdateWindow(app.hwnd);
        RedrawWindow(
            app.hwnd,
            null(),
            null_mut(),
            RDW_UPDATENOW | RDW_ALLCHILDREN,
        );
        app.command(NAV + 4);
        let pending = |hwnd: HWND| GetUpdateRect(hwnd, null_mut(), 0) != 0;
        assert!(pending(app.field(settings::main_id(7))));
        assert_eq!(
            GetWindowLongW(app.field(NAV + 7), GWL_STYLE) as u32 & WS_VISIBLE,
            0
        );
        assert!(pending(app.field(settings::main_id(4))));
        assert!(pending(app.field(NAV + 4)));
        assert!(!pending(app.field(NAV + 1)));
        assert!(!pending(app.field(SAVE)));
        assert!(pending(app.page_host));
        DestroyWindow(app.hwnd);
        app.release_resources();
    });
}

#[test]
fn settings_idle_timer_builds_kept_pages_once_the_window_is_shown() {
    on_isolated_desktop(|| unsafe {
        let mut app = app_for_check(
            false,
            96,
            &std::env::temp_dir().join("litetray-idle-build-unused.json"),
        );
        app.page = settings::PANEL;
        app.render();
        let hwnd = app.hwnd;
        STATE.with(|state| *state.borrow_mut() = Some(app));
        let pump = |until: Duration, done: &dyn Fn() -> bool| {
            let end = Instant::now() + until;
            while Instant::now() < end && !done() {
                let mut message: MSG = std::mem::zeroed();
                while PeekMessageW(&mut message, hwnd, WM_TIMER, WM_TIMER, PM_REMOVE) != 0 {
                    if message.wParam == PREBUILD_TIMER {
                        DispatchMessageW(&message);
                    }
                }
                thread::sleep(Duration::from_millis(4));
            }
        };
        let kept = || STATE.with(|state| state.borrow().as_ref().unwrap().settings_cache.len());
        let ready = || {
            STATE.with(|state| {
                state
                    .borrow()
                    .as_ref()
                    .unwrap()
                    .pending_kept_page()
                    .is_none()
            })
        };
        pump(Duration::from_millis(400), &|| false);
        assert_eq!(kept(), 0, "a hidden settings window must stay idle");

        // Showing the window is the only trigger: no page was visited.
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        pump(Duration::from_secs(8), &ready);
        assert!(ready());
        assert_eq!(kept(), settings::KEPT_PAGES.len() - 1);
        // The timer stops once every page is built.
        pump(Duration::from_millis(400), &|| false);
        let mut message: MSG = std::mem::zeroed();
        assert_eq!(
            PeekMessageW(&mut message, hwnd, WM_TIMER, WM_TIMER, PM_NOREMOVE),
            0,
            "the idle timer must end with the last page"
        );

        // While App is borrowed (a modal prompt), a tick changes nothing and
        // the timer survives to finish the work afterwards.
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            let app = state.as_mut().unwrap();
            app.command(NAV + 1);
            app.command(settings::PRESET + 2);
            assert!(app.pending_kept_page().is_some());
            pump(Duration::from_millis(400), &|| false);
            assert!(app.pending_kept_page().is_some());
        });
        pump(Duration::from_secs(8), &ready);
        assert!(
            ready(),
            "every kept page except the shown one is ready again"
        );
        assert_eq!(kept(), settings::KEPT_PAGES.len() - 1);

        // A hidden window stops building.
        ShowWindow(hwnd, SW_HIDE);
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            let app = state.as_mut().unwrap();
            app.command(settings::PRESET + 3);
            SetTimer(hwnd, PREBUILD_TIMER, 10, None);
        });
        assert!(!ready());
        pump(Duration::from_millis(300), &|| false);
        assert!(!ready(), "a hidden settings window must stay idle");
        STATE.with(|state| {
            let mut app = state.borrow_mut().take().unwrap();
            DestroyWindow(hwnd);
            app.release_resources();
        });
        RoUninitialize();
    });
}

#[test]
fn settings_switches_preserve_chrome_drafts_and_native_font_choices() {
    on_isolated_desktop(|| unsafe {
        let mut app = app_for_check(
            false,
            96,
            &std::env::temp_dir().join("litetray-settings-unused.json"),
        );
        app.page = 1;
        app.render();
        let navigation = app.field(NAV + 1);
        let title = app.field(901);
        set_text(app.field(201), "%time% · 自定义");
        app.command(NAV + 7);
        assert_eq!(
            app.field(NAV + 1),
            navigation,
            "page changes must not recreate navigation"
        );
        assert_eq!(app.field(901), title, "header survives page changes");
        assert!(
            SendMessageW(app.field(205), CB_GETCOUNT, 0, 0) > 1,
            "font picker must enumerate installed fonts"
        );
        assert_eq!(app.text(806), "沿用公共字体");
        let text = app.field(804);
        set_text(text, &"长备注\r\n".repeat(100));
        assert_ne!(
            GetWindowLongW(text, GWL_STYLE) as u32 & WS_VSCROLL,
            0,
            "overflow must remain scrollable"
        );
        set_text(text, "一行提示");
        assert_eq!(
            GetWindowLongW(text, GWL_STYLE) as u32 & WS_VSCROLL,
            0,
            "short text must not carry an empty scrollbar"
        );
        app.command(NAV + 1);
        assert_eq!(app.text(201), "%time% · 自定义");
        for index in 0..settings::PRESETS.len() {
            app.command(settings::PRESET + index as u16);
            app.collect_page().unwrap();
            app.draft.validate().unwrap();
            assert_eq!(app.draft.clock.width, 0);
        }
        assert_eq!(
            IsWindowVisible(app.hwnd),
            0,
            "hidden rendering cannot show or activate settings"
        );
        DestroyWindow(app.hwnd);
        app.release_resources();
    });
}

#[test]
fn weather_format_controls_preserve_selection_precision_and_saved_draft() {
    on_isolated_desktop(|| unsafe {
        let path = std::env::temp_dir().join(format!(
            "litetray-weather-format-{}.json",
            std::process::id()
        ));
        let mut app = app_for_check(false, 96, &path.with_extension("agenda"));
        app.page = 1;
        app.render();
        app.command(settings::OPEN_WEATHER_FORMAT);
        assert_eq!(app.page, 10);
        assert_eq!(
            app.text(settings::WEATHER_FORMAT),
            app.saved.clock.weather_format
        );
        SendMessageW(app.field(settings::WEATHER_PRESET), CB_SETCURSEL, 2, 0);
        app.choose_weather_format(settings::WEATHER_PRESET);
        assert!(
            app.draft
                .clock
                .weather_format
                .contains("%weather_humidity%")
        );
        SendMessageW(app.field(settings::WEATHER_PRECISION), CB_SETCURSEL, 2, 0);
        app.choose_weather_format(settings::WEATHER_PRECISION);
        assert!(app.draft.clock.weather_format.contains("%weather_temp:1%"));
        set_text(app.field(settings::WEATHER_FORMAT), "前 后");
        SendMessageW(app.field(settings::WEATHER_FORMAT), EM_SETSEL, 1, 2);
        SendMessageW(app.field(settings::WEATHER_FIELD), CB_SETCURSEL, 2, 0);
        app.choose_weather_format(settings::WEATHER_FIELD);
        assert_eq!(app.draft.clock.weather_format, "前%weather_temp:1%后");
        app.command(NAV + 7);
        app.command(NAV + 10);
        assert_eq!(app.text(settings::WEATHER_FORMAT), "前%weather_temp:1%后");
        config::save(&path, &app.draft).unwrap();
        assert_eq!(
            config::load(&path).unwrap().clock.weather_format,
            "前%weather_temp:1%后"
        );
        set_text(app.field(settings::WEATHER_FORMAT), "%weather%");
        app.collect_page().unwrap();
        assert!(app.draft.validate().is_err());
        assert!(
            clock::validate_template("%weather_temp:1% %weather_rain% %weather_source%").is_ok()
        );
        std::fs::remove_file(path).unwrap();
        if let Some(output) = std::env::var_os("LITETRAY_WEATHER_FORMAT_RENDER_DIR") {
            let output = std::path::PathBuf::from(output);
            std::fs::create_dir_all(&output).unwrap();
            for dark in [false, true] {
                app.draft.appearance = if dark {
                    Appearance::Dark
                } else {
                    Appearance::Light
                };
                app.draft.clock.weather_format = clock::weather_format::PRESETS[1].1.into();
                app.recreate_resources();
                app.render();
                write_window(
                    app.hwnd,
                    &output.join(format!(
                        "weather-format-{}.bmp",
                        if dark { "dark" } else { "light" }
                    )),
                );
            }
        }
        DestroyWindow(app.hwnd);
        app.release_resources();
    });
}
#[test]
fn closing_settings_resolves_edits_before_hiding_the_window() {
    on_isolated_desktop(|| unsafe {
        let mut app = app_for_check(
            false,
            96,
            &std::env::temp_dir().join("litetray-close-ui-unused.json"),
        );
        app.page = 1;
        app.render();
        let hwnd = app.hwnd;
        STATE.with(|s| *s.borrow_mut() = Some(app));
        SendMessageW(hwnd, WM_SHOW_SETTINGS, 0, 0);
        STATE.with(|s| {
            let app = s.borrow();
            set_text(app.as_ref().unwrap().field(201), "%time% changed");
        });
        let reply = settings_prompt_reply(hwnd, IDCANCEL);
        SendMessageW(hwnd, WM_CLOSE, 0, 0);
        assert!(
            reply.join().unwrap(),
            "close silently leaves a hidden dirty draft"
        );
        assert_ne!(IsWindowVisible(hwnd), 0, "cancel must keep the editor open");
        STATE.with(|s| {
            let mut state = s.borrow_mut();
            let app = state.as_mut().unwrap();
            app.command(NAV + 7);
            set_text(app.field(804), "changed tooltip");
            app.command(NAV + 10);
        });
        let reply = settings_prompt_reply(hwnd, IDNO);
        SendMessageW(hwnd, WM_CLOSE, 0, 0);
        assert!(reply.join().unwrap());
        assert_eq!(IsWindowVisible(hwnd), 0);
        STATE.with(|s| {
            let mut app = s.borrow_mut().take().unwrap();
            for page in [1, 7, 10, 1] {
                app.command(NAV + page);
                app.collect_page().unwrap();
                assert_eq!(
                    serde_json::to_value(&app.draft).unwrap(),
                    serde_json::to_value(&app.saved).unwrap(),
                    "discarded changes must not come back from a cached page"
                );
            }
            assert!(
                app.command(EXIT),
                "closed clean settings must exit without a prompt"
            );
            DestroyWindow(hwnd);
            app.release_resources();
        });
    });
}
fn settings_prompt_reply(owner: HWND, choice: i32) -> thread::JoinHandle<bool> {
    reply_to_dialog(owner, choice, None)
}
pub(super) fn reply_to_dialog(
    owner: HWND,
    choice: i32,
    color: Option<u32>,
) -> thread::JoinHandle<bool> {
    let owner = owner as usize;
    let ui_thread = unsafe { GetCurrentThreadId() };
    thread::spawn(move || unsafe {
        unsafe extern "system" fn find(window: HWND, data: LPARAM) -> i32 {
            unsafe {
                let (owner, found) = &mut *(data as *mut (usize, HWND));
                let mut class = [0u16; 32];
                let length = GetClassNameW(window, class.as_mut_ptr(), class.len() as i32);
                if GetWindow(window, GW_OWNER) as usize == *owner
                    && String::from_utf16_lossy(&class[..length.max(0) as usize]) == "#32770"
                {
                    *found = window;
                }
                1
            }
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut state: (usize, HWND) = (owner, null_mut());
        while Instant::now() < deadline {
            EnumThreadWindows(ui_thread, Some(find), &mut state as *mut _ as isize);
            if !state.1.is_null() && IsWindowVisible(state.1) != 0 {
                if let Some(rgb) = color {
                    let set_color = RegisterWindowMessageW(wide("commdlg_SetRGBColor").as_ptr());
                    PostMessageW(state.1, set_color, 0, rgb as isize);
                }
                PostMessageW(state.1, WM_COMMAND, choice as usize, 0);
                return true;
            }
            thread::sleep(Duration::from_millis(5));
        }
        false
    })
}
#[test]
fn closing_settings_saves_valid_edits_and_keeps_failed_saves_open() {
    on_isolated_desktop(|| unsafe {
        let directory = std::env::temp_dir().join(format!(
            "litetray-close-save-{}-{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap()
        ));
        let previous = std::env::var_os("LITETRAY_DATA_DIR");
        std::env::set_var("LITETRAY_DATA_DIR", &directory);
        let mut app = app_for_check(false, 96, &directory.join("agenda.json"));
        app.page = 1;
        app.render();
        let hwnd = app.hwnd;
        STATE.with(|s| *s.borrow_mut() = Some(app));
        SendMessageW(hwnd, WM_SHOW_SETTINGS, 0, 0);
        let edit = STATE.with(|s| s.borrow().as_ref().unwrap().field(207));
        set_text(edit, "invalid");
        let reply = settings_prompt_reply(hwnd, IDYES);
        SendMessageW(hwnd, WM_CLOSE, 0, 0);
        assert!(reply.join().unwrap());
        assert_ne!(
            IsWindowVisible(hwnd),
            0,
            "invalid edits must remain visible"
        );
        assert_eq!(window_text(edit), "invalid");
        assert!(!directory.join("config.json").exists());

        set_text(edit, "180");
        // A directory at the destination reliably fails the real atomic save.
        std::fs::create_dir_all(directory.join("config.json")).unwrap();
        let reply = settings_prompt_reply(hwnd, IDYES);
        SendMessageW(hwnd, WM_CLOSE, 0, 0);
        assert!(reply.join().unwrap());
        assert_ne!(
            IsWindowVisible(hwnd),
            0,
            "I/O failure must not close the editor"
        );
        assert_eq!(window_text(edit), "180");
        std::fs::remove_dir(directory.join("config.json")).unwrap();

        let reply = settings_prompt_reply(hwnd, IDYES);
        SendMessageW(hwnd, WM_CLOSE, 0, 0);
        assert!(reply.join().unwrap());
        assert_eq!(IsWindowVisible(hwnd), 0);
        assert_eq!(
            config::load(&directory.join("config.json"))
                .unwrap()
                .clock
                .width,
            180
        );
        STATE.with(|s| {
            let mut app = s.borrow_mut().take().unwrap();
            assert!(app.command(EXIT));
            DestroyWindow(hwnd);
            app.release_resources();
        });
        if let Some(previous) = previous {
            std::env::set_var("LITETRAY_DATA_DIR", previous);
        } else {
            std::env::remove_var("LITETRAY_DATA_DIR");
        }
        std::fs::remove_file(directory.join("config.json")).unwrap();
        std::fs::remove_dir(directory).unwrap();
    });
}
#[test]
fn home_clock_restore_retry_never_requires_reenabling_the_clock() {
    use chronotray::taskbar_service::Status;
    use settings::{HomeClockAction, home_clock_action};
    for enabled in [false, true] {
        assert_eq!(
            home_clock_action(enabled, Some(Status::RestoreBlocked)),
            HomeClockAction::RetryRestore,
            "restoration retry must remain distinct from enabling the clock"
        );
    }
    for status in [Status::Preparing, Status::Busy, Status::Restoring] {
        assert_eq!(
            home_clock_action(false, Some(status)),
            HomeClockAction::Wait
        );
        assert_eq!(
            home_clock_action(true, Some(status)),
            HomeClockAction::Hidden
        );
    }
    assert_eq!(home_clock_action(false, None), HomeClockAction::Enable);
}

#[test]
fn home_clock_actions_are_visible_and_only_save_the_enable_preference() {
    on_isolated_desktop(|| unsafe {
        struct ProfileGuard {
            directory: std::path::PathBuf,
            parent: std::path::PathBuf,
            previous: Option<std::ffi::OsString>,
        }
        impl Drop for ProfileGuard {
            fn drop(&mut self) {
                unsafe {
                    if let Some(previous) = &self.previous {
                        std::env::set_var("LITETRAY_DATA_DIR", previous);
                    } else {
                        std::env::remove_var("LITETRAY_DATA_DIR");
                    }
                }
                if let Ok(resolved) = std::fs::canonicalize(&self.directory)
                    && resolved == self.directory
                    && resolved.parent() == Some(self.parent.as_path())
                {
                    let _ = std::fs::remove_dir_all(resolved);
                }
            }
        }
        assert!(std::env::var_os("LITETRAY_ISOLATED_SETTINGS_TEST").is_some());
        let parent = std::fs::canonicalize(std::env::temp_dir()).unwrap();
        let directory = parent.join(format!(
            "litetray-home-clock-{}-{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap()
        ));
        std::fs::create_dir(&directory).unwrap();
        let profile = ProfileGuard {
            directory: std::fs::canonicalize(directory).unwrap(),
            parent,
            previous: std::env::var_os("LITETRAY_DATA_DIR"),
        };
        std::env::set_var("LITETRAY_DATA_DIR", &profile.directory);
        let config_path = profile.directory.join("config.json");
        let mut app = app_for_check(false, 96, &profile.directory.join("agenda.json"));
        let saved = app.saved.clone();
        // A shortcut on Home must not apply or reject unrelated draft edits.
        app.draft.clock.width = u32::MAX;
        app.draft.clock.top_line = "unsaved clock template".into();
        SetWindowPos(
            app.hwnd,
            null_mut(),
            0,
            0,
            app.scale(1060),
            app.scale(820),
            SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER,
        );
        app.render();
        let mut failures = vec![];
        audit_native_layout(app.hwnd, "Home clock controls", &mut failures);
        assert!(failures.is_empty(), "{}", failures.join("\n"));
        for id in [settings::HOME_CLOCK_ACTION, settings::main_id(1)] {
            assert!(!app.field(id).is_null());
            assert_ne!(
                GetWindowLongW(app.field(id), GWL_STYLE) as u32 & WS_TABSTOP,
                0
            );
            assert_ne!(IsWindowEnabled(app.field(id)), 0);
        }
        assert_eq!(
            window_text(app.field(settings::HOME_CLOCK_ACTION)),
            "启用任务栏时钟"
        );
        assert!(!app.saved.tray.clock_enabled && !config_path.exists());
        let hwnd = app.hwnd;
        let action = app.field(settings::HOME_CLOCK_ACTION);
        let settings = app.field(settings::main_id(1));
        STATE.with(|state| *state.borrow_mut() = Some(app));

        // The real save failure must not enable a connection or alter drafts.
        std::fs::create_dir(&config_path).unwrap();
        SendMessageW(action, BM_CLICK, 0, 0);
        STATE.with(|state| {
            let state = state.borrow();
            let app = state.as_ref().unwrap();
            assert!(!app.saved.tray.clock_enabled && !app.draft.tray.clock_enabled);
            assert!(app.taskbar.is_none());
        });
        std::fs::remove_dir(&config_path).unwrap();

        SendMessageW(action, BM_CLICK, 0, 0);
        let mut expected = saved.clone();
        expected.tray.clock_enabled = true;
        assert_eq!(
            serde_json::to_value(config::load(&config_path).unwrap()).unwrap(),
            serde_json::to_value(&expected).unwrap()
        );
        STATE.with(|state| {
            let state = state.borrow();
            let app = state.as_ref().unwrap();
            assert!(app.saved.tray.clock_enabled && app.draft.tray.clock_enabled);
            assert_eq!(app.draft.clock.width, u32::MAX);
            assert_eq!(app.draft.clock.top_line, "unsaved clock template");
            assert!(
                app.taskbar.is_none(),
                "fixture must not connect to Explorer"
            );
            assert_eq!(GetWindowLongW(action, GWL_STYLE) as u32 & WS_VISIBLE, 0);
        });
        SendMessageW(settings, BM_CLICK, 0, 0);
        let restore = STATE.with(|state| state.borrow().as_ref().unwrap().field(213));
        SendMessageW(restore, BM_CLICK, 0, 0);
        assert_eq!(
            serde_json::to_value(config::load(&config_path).unwrap()).unwrap(),
            serde_json::to_value(&saved).unwrap(),
            "restoring Windows clock must persist the user's disabled choice"
        );
        assert_eq!(GetWindowLongW(action, GWL_STYLE) as u32 & WS_VISIBLE, 0);
        STATE.with(|state| {
            let mut app = state.borrow_mut().take().unwrap();
            assert_eq!(
                app.page, 1,
                "Clock navigation must open Clock content on one click"
            );
            assert!(!app.field(212).is_null() && !app.field(213).is_null());
            assert!(!app.saved.tray.clock_enabled);
            assert_eq!(app.draft.clock.width, u32::MAX);
            assert_eq!(app.text(201), "unsaved clock template");
            DestroyWindow(hwnd);
            app.release_resources();
        });
    });
}

#[test]
fn home_clock_labels_follow_language_and_saved_disabled_choice() {
    on_isolated_desktop(|| unsafe {
        for dark in [false, true] {
            let mut app = app_for_check(
                dark,
                96,
                &std::env::temp_dir().join("litetray-home-clock-labels-unused.json"),
            );
            app.saved.language = Language::En;
            app.draft.language = Language::En;
            app.recreate_resources();
            app.render();
            assert_eq!(
                window_text(app.field(settings::HOME_CLOCK_ACTION)),
                "Enable taskbar clock"
            );
            app.saved.tray.clock_enabled = true;
            app.update_views();
            assert_eq!(
                GetWindowLongW(app.field(settings::HOME_CLOCK_ACTION), GWL_STYLE) as u32
                    & WS_VISIBLE,
                0
            );
            app.saved.tray.clock_enabled = false;
            app.render();
            assert_eq!(
                window_text(app.field(settings::HOME_CLOCK_ACTION)),
                "Enable taskbar clock"
            );
            assert!(
                !app.saved.tray.clock_enabled,
                "opening Home must not enable a saved-disabled clock"
            );
            if let Some(directory) = std::env::var_os("LITETRAY_HOME_CLOCK_RENDER_DIR") {
                let directory = std::path::PathBuf::from(directory);
                std::fs::create_dir_all(&directory).unwrap();
                write_window(
                    app.hwnd,
                    &directory.join(if dark {
                        "home-clock-en-dark.bmp"
                    } else {
                        "home-clock-en-light.bmp"
                    }),
                );
            }
            app.saved.language = Language::ZhCn;
            app.draft.language = Language::ZhCn;
            app.recreate_resources();
            app.render();
            assert_eq!(
                window_text(app.field(settings::HOME_CLOCK_ACTION)),
                "启用任务栏时钟"
            );
            assert_ne!(
                GetWindowLongW(app.field(settings::HOME_CLOCK_ACTION), GWL_STYLE) as u32
                    & WS_VISIBLE,
                0
            );
            if let Some(directory) = std::env::var_os("LITETRAY_HOME_CLOCK_RENDER_DIR") {
                let directory = std::path::PathBuf::from(directory);
                write_window(
                    app.hwnd,
                    &directory.join(if dark {
                        "home-clock-zh-dark.bmp"
                    } else {
                        "home-clock-zh-light.bmp"
                    }),
                );
            }
            DestroyWindow(app.hwnd);
            app.release_resources();
        }
    });
}

#[test]
fn appearance_preview_opens_the_flyout_on_mouse_click() {
    on_isolated_desktop(|| unsafe {
        let profile = proxy_checks::Profile::new();
        let mut app = app_for_check(true, 120, &profile.directory.join("agenda.json"));
        app.page = appearance_settings::PAGE;
        app.render();
        ShowWindow(app.hwnd, SW_SHOW);
        app.prewarm_canvas();
        let preview = app.field(appearance_settings::PREVIEW);
        let mut rect = RECT::default();
        assert_ne!(GetClientRect(preview, &mut rect), 0);
        let point = (((rect.bottom / 2) << 16) | (rect.right / 2)) as isize;
        STATE.with(|state| *state.borrow_mut() = Some(app));
        SendMessageW(preview, WM_LBUTTONDOWN, 1, point);
        assert_eq!(GetCapture(), preview);
        SendMessageW(preview, WM_LBUTTONUP, 0, point);
        let mut app = STATE.with(|state| state.borrow_mut().take().unwrap());
        assert_ne!(IsWindowVisible(app.panel), 0);
        DestroyWindow(app.panel);
        DestroyWindow(app.hwnd);
        app.release_resources();
    });
}

#[test]
fn preview_margins_match_settings_surface() {
    on_isolated_desktop(|| unsafe {
        let profile = proxy_checks::Profile::new();
        for dark in [false, true] {
            for code in [false, true] {
                let mut app = app_for_check(dark, 120, &profile.directory.join("agenda.json"));
                if code {
                    let interface = &mut app.saved.interface;
                    interface.skin = config::Skin::Code;
                    interface.style = config::InterfaceStyle::SoftSkeuomorphic;
                    interface.corners = config::CornerStyle::Square;
                    interface.calendar_layout = config::CalendarLayout::Stacked;
                    interface.font_family = Some("Consolas".into());
                    for item in &mut interface.panel_content.0 {
                        item.visible = true;
                    }
                    app.draft.interface = app.saved.interface.clone();
                    app.recreate_resources();
                }
                for page in [appearance_settings::PAGE, settings::PANEL] {
                    app.page = page;
                    app.render();
                    let preview = app.field(appearance_settings::PREVIEW);
                    let mut rect = RECT::default();
                    assert_ne!(GetClientRect(preview, &mut rect), 0);
                    let mut viewport = RECT::default();
                    assert_ne!(GetClientRect(app.page_host, &mut viewport), 0);
                    let inset = viewport.bottom - rect.bottom;
                    assert!((inset - app.scale(40)).abs() <= app.scale(2));
                    let frame = design::PaintBuffer::offscreen(rect.right, rect.bottom).unwrap();
                    SendMessageW(
                        preview,
                        WM_PRINTCLIENT,
                        frame.dc as usize,
                        PRF_CLIENT as isize,
                    );
                    let margin = app.scale(3);
                    for x in [margin, rect.right - margin] {
                        for y in [rect.bottom / 2, rect.bottom - margin] {
                            assert_eq!(
                                GetPixel(frame.dc, x, y),
                                design::Theme::new(dark).surface,
                                "page {page}, dark={dark}, code={code}, ({x}, {y})"
                            );
                        }
                    }
                    if let Some(dir) = std::env::var_os("LITETRAY_PREVIEW_RENDER_DIR") {
                        let mode = if dark { "dark" } else { "light" };
                        let skin = if code { "code" } else { "standard" };
                        let file = format!("{skin}-{mode}-{page}.bmp");
                        write_window(app.hwnd, &std::path::PathBuf::from(dir).join(file));
                    }
                }
                DestroyWindow(app.hwnd);
                app.release_resources();
            }
        }
    });
}

#[test]
fn settings_actions_follow_native_changes_across_pages_and_invalid_edits() {
    on_isolated_desktop(|| unsafe {
        let mut app = app_for_check(
            true,
            96,
            &std::env::temp_dir().join("litetray-actions-test.json"),
        );
        app.page = settings::PANEL;
        app.render();
        STATE.with(|s| *s.borrow_mut() = Some(app));
        let control = |id| STATE.with(|s| s.borrow().as_ref().unwrap().field(id));
        let click = |id| {
            SendMessageW(control(id), BM_CLICK, 0, 0);
        };
        let verify = |visible| {
            for id in [SAVE, settings::DISCARD] {
                assert_eq!(
                    GetWindowLongW(control(id), GWL_STYLE) as u32 & WS_VISIBLE != 0,
                    visible,
                    "draft button {id}"
                );
            }
        };
        verify(false);
        click(NAV + 3);
        let list = control(404);
        let choices = control(405);
        assert_eq!(SendMessageW(choices, CB_GETCOUNT, 0, 0), 2);
        assert_eq!(IsWindowEnabled(control(408)), 0);
        click(409);
        verify(true);
        assert_eq!(SendMessageW(list, LB_GETCURSEL, 0, 0), 1);
        click(408);
        verify(false);
        click(406);
        verify(true);
        click(406);
        assert_eq!(SendMessageW(list, LB_GETCOUNT, 0, 0), 5);
        assert_eq!(IsWindowEnabled(control(406)), 0);
        assert_eq!(IsWindowEnabled(control(409)), 0);
        click(407);
        click(407);
        verify(false);
        click(NAV + settings::PANEL as u16);
        click(panel_settings::CHECK);
        verify(true);
        click(NAV + appearance_settings::PAGE as u16);
        verify(true);
        click(NAV + settings::PANEL as u16);
        click(panel_settings::CHECK);
        verify(false);
        click(NAV + 1);
        let width = window_text(control(207));
        set_text(control(207), "-");
        verify(true);
        let hwnd = STATE.with(|s| s.borrow().as_ref().unwrap().hwnd);
        SendMessageW(hwnd, WM_SIZE, SIZE_RESTORED as usize, 0);
        assert_eq!(window_text(control(207)), "-");
        verify(true);
        set_text(control(207), &width);
        verify(false);
        let mut app = STATE.with(|s| s.borrow_mut().take().unwrap());
        DestroyWindow(app.hwnd);
        app.release_resources();
    });
}

#[test]
fn settings_browsing_does_not_create_unsaved_changes() {
    on_isolated_desktop(|| unsafe {
        let mut profiles = vec![];
        for enabled in [false, true] {
            for show_icons in [false, true] {
                let mut config = Config::default();
                config.tray.enabled = enabled;
                config.tray.show_icons = show_icons;
                profiles.push((format!("enabled={enabled}, icons={show_icons}"), config));
            }
        }
        if let Some(path) = std::env::var_os("LITETRAY_SETTINGS_PROFILE_CHECK") {
            profiles.push((
                "profile".into(),
                serde_json::from_slice::<Config>(&std::fs::read(path).unwrap()).unwrap(),
            ));
        }
        let mut differences = vec![];
        for (name, config) in profiles {
            let mut app = app_for_check(
                false,
                96,
                &std::env::temp_dir().join("litetray-browsing-ui-unused.json"),
            );
            app.draft = config.clone();
            app.saved = config;
            app.render();
            for page in (1..PAGES.len()).chain((1..PAGES.len()).rev()) {
                let title = PAGES[page];
                app.command(NAV + page as u16);
                app.collect_page().unwrap();
                let before = serde_json::to_value(&app.saved).unwrap();
                let after = serde_json::to_value(&app.draft).unwrap();
                for (key, value) in before.as_object().unwrap() {
                    if after[key] != *value {
                        differences.push(format!(
                            "{name}/{title}/{key}: saved={value}, draft={}",
                            after[key]
                        ));
                    }
                }
            }
            if differences.is_empty() {
                assert!(
                    app.command(EXIT),
                    "browsing must not trigger the exit prompt"
                );
            }
            DestroyWindow(app.hwnd);
            app.release_resources();
        }
        assert!(
            differences.is_empty(),
            "browsing triggers the unsaved-settings exit prompt:\n{}",
            differences.join("\n")
        );
    });
}
#[test]
fn clock_fields_replace_the_selected_text_on_each_line() {
    on_isolated_desktop(|| unsafe {
        let mut app = app_for_check(
            false,
            96,
            &std::env::temp_dir().join("litetray-insert-unused.json"),
        );
        app.page = 1;
        app.render();
        let root = app.hwnd;
        let preview = app.field(widgets::PREVIEW);
        STATE.with(|state| *state.borrow_mut() = Some(app));
        for (edit_id, menu_id, index, expected) in [
            (201, settings::TOP_TOKEN, 1, "甲%time%乙"),
            (202, settings::BOTTOM_TOKEN, 2, "甲%date%乙"),
        ] {
            let (edit, menu) = STATE.with(|state| {
                let app = state.borrow();
                let app = app.as_ref().unwrap();
                (app.field(edit_id), app.field(menu_id))
            });
            set_text(edit, "甲替换乙");
            SendMessageW(edit, EM_SETSEL, 1, 3);
            SendMessageW(menu, CB_SETCURSEL, index, 0);
            SendMessageW(
                root,
                WM_COMMAND,
                menu_id as usize | ((CBN_SELCHANGE as usize) << 16),
                menu as isize,
            );
            assert_eq!(window_text(edit), expected);
            assert_eq!(SendMessageW(edit, EM_GETSEL, 0, 0), 7 | (7 << 16));
            assert_eq!(SendMessageW(menu, CB_GETCURSEL, 0, 0), 0);
        }
        let mut app = STATE.with(|state| state.borrow_mut().take().unwrap());
        let clock = widgets::preview_clock(preview);
        assert_eq!(clock.top_line, "甲%time%乙");
        assert_eq!(clock.bottom_line, "甲%date%乙");
        DestroyWindow(root);
        app.release_resources();
    });
}
#[test]
fn clock_lunar_fields_insert_preview_and_fit_dropdown() {
    for (token, _) in clock::lunar_format::FIELDS {
        let wrapped = format!("%{token}%");
        assert!(
            settings::TOOLTIP_FIELDS.iter().any(|(_, t)| *t == wrapped),
            "missing lunar field {wrapped} in settings::TOOLTIP_FIELDS"
        );
        if !matches!(*token, "almanac_suitable" | "almanac_avoid") {
            assert!(
                settings::LINE_FIELDS.iter().any(|(_, t)| *t == wrapped),
                "missing lunar field {wrapped} in settings::LINE_FIELDS"
            );
        }
    }
    on_isolated_desktop(|| unsafe {
        let check_dropdown = |app: &App, menu_id: u16, expected_count: usize, ctx: &str| {
            let menu = app.field(menu_id);
            let dropped_width = SendMessageW(menu, CB_GETDROPPEDWIDTH, 0, 0) as i32;
            let count = SendMessageW(menu, CB_GETCOUNT, 0, 0) as usize;
            assert_eq!(count, expected_count, "{ctx}");
            let dc = GetDC(menu);
            let old = SelectObject(dc, SendMessageW(menu, WM_GETFONT, 0, 0) as HGDIOBJ);
            for index in 0..count {
                let len = SendMessageW(menu, CB_GETLBTEXTLEN, index, 0).max(0) as usize;
                let mut buf = vec![0u16; len + 1];
                SendMessageW(menu, CB_GETLBTEXT, index, buf.as_mut_ptr() as isize);
                let label = String::from_utf16_lossy(&buf[..len]);
                if index > 0 {
                    assert!(
                        label.contains(" · "),
                        "{ctx} item[{index}] '{label}' missing live sample"
                    );
                }
                let mut extent: SIZE = std::mem::zeroed();
                GetTextExtentPoint32W(dc, buf.as_ptr(), len as i32, &mut extent);
                assert!(
                    extent.cx + app.scale(32) <= dropped_width,
                    "{ctx} item[{index}] '{label}' needs {}, dropdown={dropped_width}",
                    extent.cx + app.scale(32)
                );
            }
            SelectObject(dc, old);
            ReleaseDC(menu, dc);
        };
        for (language, code) in [
            (Language::ZhCn, false),
            (Language::ZhCn, true),
            (Language::En, false),
            (Language::En, true),
        ] {
            let mut app = app_for_check(
                false,
                96,
                &std::env::temp_dir().join("litetray-lunar-insert-unused.json"),
            );
            app.saved.language = language;
            app.draft.language = language;
            if code {
                app.saved.interface.skin = config::Skin::Code;
                app.draft.interface.skin = config::Skin::Code;
            }
            app.recreate_resources();
            app.page = 1;
            app.render();
            let root = app.hwnd;
            let preview = app.field(widgets::PREVIEW);

            app.command(settings::FORMAT_HELP);
            let mut failures = vec![];
            audit_native_layout(
                app.hwnd,
                &format!("lunar-help language={language:?} code={code}"),
                &mut failures,
            );
            assert!(failures.is_empty(), "{}", failures.join("\n"));

            check_dropdown(
                &app,
                settings::TOP_TOKEN,
                settings::LINE_FIELDS.len() + 1,
                &format!("page1 language={language:?} code={code}"),
            );

            STATE.with(|state| *state.borrow_mut() = Some(app));
            for wrapped in [
                "%week%",
                "%weather_temp%",
                "%lunar%",
                "%lunar_smart%",
                "%lunar_short%",
                "%lunar_full%",
                "%lunar_year%",
                "%lunar_month%",
                "%lunar_day%",
                "%lunar_zodiac%",
                "%solar_term%",
                "%festival%",
                "%lunar_cycles%",
                "%year2%",
                "%hour12%",
            ] {
                let menu_index = settings::LINE_FIELDS
                    .iter()
                    .position(|(_, t)| *t == wrapped)
                    .unwrap()
                    + 1;
                let (edit, menu) = STATE.with(|state| {
                    let app = state.borrow();
                    let app = app.as_ref().unwrap();
                    (app.field(201), app.field(settings::TOP_TOKEN))
                });
                set_text(edit, "前替后");
                SendMessageW(edit, EM_SETSEL, 1, 2);
                SendMessageW(menu, CB_SETCURSEL, menu_index, 0);
                SendMessageW(
                    root,
                    WM_COMMAND,
                    settings::TOP_TOKEN as usize | ((CBN_SELCHANGE as usize) << 16),
                    menu as isize,
                );
                let expected = format!("前{wrapped}后");
                assert_eq!(window_text(edit), expected);
                assert_eq!(SendMessageW(menu, CB_GETCURSEL, 0, 0), 0);
                assert_eq!(widgets::preview_clock(preview).top_line, expected);
            }

            let mut app = STATE.with(|state| state.borrow_mut().take().unwrap());
            app.collect_page().unwrap();

            // Page 7 (style & hover tooltip): verify layout in both modern and classic modes,
            // dropdown width fit for all tooltip fields, and field insertion into Edit 804.
            for classic in [false, true] {
                app.classic_mode = classic;
                app.page = 7;
                app.render();
                let mut page7_failures = vec![];
                audit_native_layout(
                    app.hwnd,
                    &format!("page7 language={language:?} code={code} classic={classic}"),
                    &mut page7_failures,
                );
                assert!(page7_failures.is_empty(), "{}", page7_failures.join("\n"));
            }
            app.classic_mode = false;
            app.page = 7;
            app.render();
            check_dropdown(
                &app,
                settings::TOOLTIP_TOKEN,
                settings::TOOLTIP_FIELDS.len() + 1,
                &format!("page7 language={language:?} code={code}"),
            );
            STATE.with(|state| *state.borrow_mut() = Some(app));
            for wrapped in [
                "%lunar_smart%",
                "%lunar_cycles%",
                "%almanac_suitable%",
                "%almanac_avoid%",
                "%week%",
                "%weather_feels%",
                "%weather_humidity%",
                "%weather_3day%",
                "%weather_recent%",
                "%divider%",
                "%newline%",
            ] {
                let menu_index = settings::TOOLTIP_FIELDS
                    .iter()
                    .position(|(_, t)| *t == wrapped)
                    .unwrap()
                    + 1;
                let (edit, menu) = STATE.with(|state| {
                    let app = state.borrow();
                    let app = app.as_ref().unwrap();
                    (app.field(804), app.field(settings::TOOLTIP_TOKEN))
                });
                set_text(edit, "前替后");
                SendMessageW(edit, EM_SETSEL, 1, 2);
                SendMessageW(menu, CB_SETCURSEL, menu_index, 0);
                SendMessageW(
                    root,
                    WM_COMMAND,
                    settings::TOOLTIP_TOKEN as usize | ((CBN_SELCHANGE as usize) << 16),
                    menu as isize,
                );
                let expected = format!("前{wrapped}后");
                assert_eq!(window_text(edit), expected);
                assert_eq!(SendMessageW(menu, CB_GETCURSEL, 0, 0), 0);
                let saved_tip = STATE.with(|state| {
                    state.borrow().as_ref().unwrap().draft.clock.tooltip_line.clone()
                });
                assert_eq!(saved_tip, expected);
                let sample_text = STATE.with(|state| {
                    window_text(state.borrow().as_ref().unwrap().field(settings::TOOLTIP_SAMPLE))
                });
                assert!(
                    sample_text.contains('：') && !sample_text.contains(wrapped),
                    "tooltip sample did not format {wrapped}: {sample_text}"
                );
            }
            let mut app = STATE.with(|state| state.borrow_mut().take().unwrap());
            app.collect_page().unwrap();
            DestroyWindow(root);
            app.release_resources();
        }
    });
}

#[test]
fn settings_date_patterns_preview_validate_and_survive_navigation() {
    on_isolated_desktop(|| unsafe {
        let mut app = app_for_check(
            false,
            96,
            &std::env::temp_dir().join("litetray-pattern-ui-unused.json"),
        );
        app.page = 1;
        app.render();
        app.collect_page().unwrap();
        assert_eq!(
            serde_json::to_value(&app.draft).unwrap(),
            serde_json::to_value(&app.saved).unwrap(),
            "opening formats must not mark an old configuration as edited"
        );
        set_text(app.field(214), "yyyymmdd");
        set_text(app.field(215), "HH:mm:ss");
        app.collect_page().unwrap();
        app.update_clock_samples();
        assert!(
            app.text(216)
                .ends_with(&Local::now().format("%Y%m%d").to_string())
        );
        app.command(NAV + 7);
        app.command(NAV + 1);
        assert_eq!(app.text(214), "yyyymmdd");
        assert_eq!(app.text(215), "HH:mm:ss");
        set_text(app.field(215), "HH:mm");
        app.collect_page().unwrap();
        assert!(!clock::needs_second_ticks(&app.draft.clock));
        set_text(app.field(214), "yyy-MM-dd");
        app.collect_page().unwrap();
        app.update_clock_samples();
        assert!(app.draft.validate().is_err());
        assert!(app.text(216).contains("请检查格式"));
        assert!(app.text(218).contains("不支持格式"));
        app.command(settings::PRESET + 3);
        assert_eq!(app.text(214), "yyyymmdd");
        let selected = |id| !GetPropW(app.field(id), wide("LiteTray.Selected").as_ptr()).is_null();
        assert!(selected(settings::PRESET + 3));
        assert!(!selected(settings::PRESET));
        app.draft.validate().unwrap();
        DestroyWindow(app.hwnd);
        app.release_resources();
    });
}
fn compatibility_snapshot_for_check() -> compatibility::Snapshot {
    use chronotray::compatibility::{
        Feature, FeatureReport, FeatureStatus, ModuleReport, ModuleStatus, Report,
    };
    // Deterministic display data, never a scan of the host or evidence of a
    // live session. Every settings fixture suppresses automatic collection.
    let supported_profiles = chronotray::compatibility::support_catalog().unwrap();
    let profile = supported_profiles
        .iter()
        .find(|profile| profile.profile_id == "windows11-26300.9818-x64")
        .unwrap();
    let modules = profile
        .modules
        .iter()
        .map(|module| ModuleReport {
            name: module.name.clone(),
            relative_path: module.relative_path.clone(),
            status: ModuleStatus::Matched,
            image: Some(chronotray::pe::ImageIdentity {
                machine: module.identity.machine,
                image_size: module.identity.image_size,
                timestamp: module.identity.timestamp,
                sha256: module.sha256.clone(),
                pdb_name: format!("{}.pdb", module.name.trim_end_matches(".dll")),
                pdb_key: "synthetic-display-only".into(),
                pdb_guid: module.identity.pdb_guid,
                pdb_age: module.identity.pdb_age,
            }),
            reason: None,
            recognition: Some(chronotray::compatibility::RecognitionReport {
                basis: litetray_adapter_protocol::compatibility::MatchBasis::ExactImage,
                evidence_profile: profile.profile_id.clone(),
                implementation: "Synthetic display fixture; not live evidence".into(),
            }),
        })
        .collect();
    let features = [
        Feature::ClockAppearance,
        Feature::ClockInput,
        Feature::TrayMirroring,
        Feature::SystemAreas,
    ]
    .into_iter()
    .map(|feature| FeatureReport {
        feature,
        status: FeatureStatus::DiskMatchedLiveCheckRequired,
        required_modules: profile.modules[..if matches!(
            feature,
            Feature::ClockAppearance | Feature::ClockInput
        ) {
            2
        } else {
            3
        }]
            .iter()
            .map(|module| module.name.clone())
            .collect(),
        reasons: vec![],
        baseline_limitations: match feature {
            Feature::ClockAppearance => vec![],
            Feature::ClockInput => vec![],
            Feature::TrayMirroring => {
                vec!["third_party_hover_popups_require_separate_validation"]
            }
            Feature::SystemAreas => {
                vec!["system_icon_and_cross_monitor_menu_validation_incomplete"]
            }
        },
    })
    .collect();
    compatibility::Snapshot {
        checked_at: chrono::DateTime::parse_from_rfc3339("2026-11-08T14:42:06Z")
            .unwrap()
            .with_timezone(&Utc),
        os: compatibility::OperatingSystem {
            build: 26300,
            ubr: Some(9818),
            display_version: Some("26H2".into()),
            edition: Some("Professional (sample)".into()),
            architecture: "x64".into(),
            taskbar_shell: None,
        },
        report: Report {
            schema: 1,
            scope: "disk_only",
            os_build: Some(26300),
            collector_architecture: "x86_64",
            explorer_accessed: false,
            network_accessed: false,
            loaded_modules_checked: false,
            runtime_topology_checked: false,
            profile_id: Some(profile.profile_id.clone()),
            profile_selection_reason: None,
            all_profile_images_matched: true,
            implementation: None,
            modules,
            other_images: vec![],
            features,
        },
        supported_profiles,
    }
}

pub(super) unsafe fn app_for_check(dark: bool, dpi: u32, path: &std::path::Path) -> App {
    unsafe {
        let _ = RoInitialize(RO_INIT_SINGLETHREADED);
        InitCommonControlsEx(&INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_STANDARD_CLASSES | ICC_BAR_CLASSES,
        });
        let class = wide("LiteTray.VisualCheck.1");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: GetModuleHandleW(null()),
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        });
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(panel_proc),
            hInstance: GetModuleHandleW(null()),
            lpszClassName: wide(PANEL_CLASS).as_ptr(),
            ..std::mem::zeroed()
        });
        let hwnd = CreateWindowExW(
            WS_EX_CONTROLPARENT,
            class.as_ptr(),
            wide("ChronoTray visual fixture").as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            0,
            0,
            (1120 * dpi / 96) as i32,
            (920 * dpi / 96) as i32,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!hwnd.is_null());
        // Native children query their actual monitor DPI. Use the same scale
        // for the parent layout so offscreen checks cannot mix two DPIs.
        let dpi = GetDpiForWindow(hwnd).max(96);
        SetWindowPos(
            hwnd,
            null_mut(),
            0,
            0,
            (1120 * dpi / 96) as i32,
            (920 * dpi / 96) as i32,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        SetPropW(
            hwnd,
            wide("LiteTray.SettingsSurface").as_ptr(),
            1usize as HANDLE,
        );
        let mut config = Config {
            language: Language::ZhCn,
            appearance: if dark {
                Appearance::Dark
            } else {
                Appearance::Light
            },
            ..Default::default()
        };
        config.weather.enabled = false;
        let (tx, rx) = mpsc::channel();
        let store = Rc::new(RefCell::new(organizer::Store::open(path)));
        let today = Local::now().date_naive();
        for (kind, name, offset) in [
            (organizer::Kind::Todo, "阅读半小时", 0),
            (organizer::Kind::Event, "整理下周计划", 1),
            (organizer::Kind::Birthday, "家人的生日", 0),
            (organizer::Kind::Anniversary, "重要的纪念日", 12),
            (organizer::Kind::Countdown, "距离下次旅行", 30),
            (organizer::Kind::Alarm, "早间提醒", 1),
        ] {
            let mut entry = organizer::Entry::new(kind, today + Days::new(offset));
            entry.title = name.into();
            if kind == organizer::Kind::Alarm {
                entry.time = chrono::NaiveTime::from_hms_opt(8, 0, 0);
            }
            store.borrow_mut().data.put(entry).unwrap();
        }
        let mut app = App {
            hwnd,
            page_host: null_mut(),
            sidebar: null_mut(),
            shell_layout: None,
            settings_key: None,
            settings_cache: vec![],
            organizer: store,
            agenda_state: HashMap::new(),
            holidays: Rc::new(RefCell::new(holidays::Catalog::default())),
            history: Default::default(),
            holiday_queue: Default::default(),
            holiday_active: None,
            notices: Default::default(),
            next_notice: Instant::now(),
            panel_cache: vec![],
            panel: null_mut(),
            preview: None,
            desktop_clocks: Default::default(),
            desktop_clock_error: None,
            classic_mode: false,
            classic_clock_disabled_runtime: false,
            taskbar: None,
            pending_activation: VecDeque::new(),
            children: vec![],
            fields: HashMap::new(),
            font: null_mut(),
            title_font: null_mut(),
            background: null_mut(),
            edit_background: null_mut(),
            surface_background: null_mut(),
            dpi,
            page: settings::PANEL,
            draft: config.clone(),
            saved: config,
            status: "界面验证 · 示例日程 · 不触发提醒".into(),
            taskbar_status: None,
            weather: None,
            location: Default::default(),
            proxy_test: Default::default(),
            cloud: Default::default(),
            time_sync: Default::default(),
            update: None,

            monitor_snapshot: monitors::Snapshot {
                displays: vec![],
                warnings: vec![],
            },
            monitor_rows: vec![],
            tx,
            rx,
            weather_busy: false,
            weather_feedback: Feedback::Idle,
            update_busy: false,
            diagnostics_busy: false,
            compatibility: compatibility::State {
                snapshot: Some(std::sync::Arc::new(compatibility_snapshot_for_check())),
                attempted: true,
                ..Default::default()
            },
            next_weather: Instant::now(),
            engine: Default::default(),
            taskbar_created: 0,
            build: 26300,
        };
        app.recreate_resources();
        app
    }
}
pub(super) unsafe fn write_window(hwnd: HWND, path: &std::path::Path) {
    unsafe { write_window_over(hwnd, path, None) }
}
/// Without a compositor the glass result cannot be photographed. Apply the
/// same alpha pass to the solid frame and blend it over a busy backdrop, so
/// halos, holes and unreadable text are visible in an offscreen artifact.
pub(super) unsafe fn write_window_glass(hwnd: HWND, path: &std::path::Path, flyout: bool) {
    unsafe { write_window_over(hwnd, path, Some(flyout)) }
}
unsafe fn write_window_over(hwnd: HWND, path: &std::path::Path, glass: Option<bool>) {
    unsafe {
        let _solid = interface::SolidRender::begin();
        let mut r: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut r);
        let dc = CreateCompatibleDC(null_mut());
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: r.right,
            biHeight: -r.bottom,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let mut bits = null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        assert!(!bitmap.is_null());
        let old = SelectObject(dc, bitmap);
        SendMessageW(hwnd, WM_PRINTCLIENT, dc as usize, PRF_CLIENT as isize);
        // WM_PRINT on a top-level window offsets child painting by its title
        // bar even when PRF_NONCLIENT is absent. Draw direct children at their
        // actual client coordinates, in z-order, for an honest layout image.
        let first = GetWindow(hwnd, GW_CHILD);
        let mut child = GetWindow(first, GW_HWNDLAST);
        while !child.is_null() {
            if GetWindowLongW(child, GWL_STYLE) as u32 & WS_VISIBLE != 0 {
                let mut bounds: RECT = std::mem::zeroed();
                GetWindowRect(child, &mut bounds);
                MapWindowPoints(null_mut(), hwnd, &mut bounds as *mut RECT as *mut POINT, 2);
                let saved = SaveDC(dc);
                IntersectClipRect(dc, bounds.left, bounds.top, bounds.right, bounds.bottom);
                SetViewportOrgEx(dc, bounds.left, bounds.top, null_mut());
                SendMessageW(
                    child,
                    WM_PRINT,
                    dc as usize,
                    (PRF_CLIENT | PRF_CHILDREN | PRF_NONCLIENT | PRF_ERASEBKGND) as isize,
                );
                RestoreDC(dc, saved);
            }
            child = GetWindow(child, GW_HWNDPREV);
        }
        GdiFlush();
        let length = (r.right * r.bottom * 4) as usize;
        if let Some(flyout) = glass {
            let pixels = std::slice::from_raw_parts_mut(bits.cast::<u8>(), length);
            interface::glass_preview(pixels, r.right as usize, flyout);
            for (index, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let x = (index % r.right as usize) as u32;
                let y = (index / r.right as usize) as u32;
                // Diagonal color bands with a bright and a dark block.
                let band = (x + y) / 90 % 4;
                let mut backdrop = [
                    [200, 120, 40],
                    [60, 170, 230],
                    [150, 60, 190],
                    [70, 190, 110],
                ][band as usize];
                if x / 220 % 3 == 1 && (y / 180).is_multiple_of(2) {
                    backdrop = [250, 250, 250];
                } else if x / 220 % 3 == 2 && y / 180 % 2 == 1 {
                    backdrop = [10, 10, 10];
                }
                let alpha = u32::from(pixel[3]);
                for channel in 0..3 {
                    // Desktop Acrylic blurs and mutes what lies behind it.
                    let behind = (backdrop[channel] + 2 * 128) / 3;
                    pixel[channel] =
                        (u32::from(pixel[channel]) + behind * (255 - alpha) / 255).min(255) as u8;
                }
                pixel[3] = 255;
            }
        }
        let mut bytes = vec![];
        bytes.extend_from_slice(b"BM");
        bytes.extend_from_slice(&((54 + length) as u32).to_le_bytes());
        bytes.extend_from_slice(&[0; 4]);
        bytes.extend_from_slice(&54u32.to_le_bytes());
        bytes.extend_from_slice(&40u32.to_le_bytes());
        bytes.extend_from_slice(&r.right.to_le_bytes());
        bytes.extend_from_slice(&(-r.bottom).to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&32u16.to_le_bytes());
        bytes.extend_from_slice(&[0; 24]);
        bytes.extend_from_slice(std::slice::from_raw_parts(bits.cast::<u8>(), length));
        std::fs::write(path, bytes).unwrap();
        SelectObject(dc, old);
        DeleteObject(bitmap);
        DeleteDC(dc);
    }
}
unsafe fn answer_prompt(owner: HWND, response: i32, capture: Option<std::path::PathBuf>) {
    thread_local! { static CAPTURE: RefCell<Option<std::path::PathBuf>> = const { RefCell::new(None) }; }
    unsafe extern "system" fn reply(owner: HWND, _: u32, id: usize, _: u32) {
        unsafe {
            KillTimer(owner, id);
            let dialog = GetWindow(owner, GW_ENABLEDPOPUP);
            if let Some(path) = CAPTURE.take() {
                write_window(dialog, &path);
            }
            let response = (id - 500) as i32;
            if response == IDOK || response == IDCANCEL {
                let key = if response == IDOK {
                    VK_RETURN
                } else {
                    VK_ESCAPE
                };
                PostMessageW(GetFocus(), WM_KEYDOWN, key as usize, 1);
            } else {
                SendMessageW(GetDlgItem(dialog, response), BM_CLICK, 0, 0);
            }
            PostMessageW(dialog, WM_CLOSE, 0, 0);
        }
    }
    CAPTURE.set(capture);
    unsafe {
        assert_ne!(SetTimer(owner, 500 + response as usize, 35, Some(reply)), 0);
    }
}

#[test]
fn settings_prompt_respects_focus_escape_and_drafts() {
    on_isolated_desktop(|| unsafe {
        let profile = proxy_checks::Profile::new();
        let mut app = app_for_check(true, 120, &profile.directory.join("agenda.json"));
        let config_path = profile.directory.join("config.json");
        app.render();
        ShowWindow(app.hwnd, SW_SHOWNORMAL);
        app.draft.clock.width = 244;
        answer_prompt(app.hwnd, IDCANCEL, None);
        assert!(!app.finish_settings(false));
        assert_eq!(app.draft.clock.width, 244);
        answer_prompt(app.hwnd, IDOK, None);
        app.command(settings::DISCARD);
        assert_eq!(app.draft.clock.width, 244);
        answer_prompt(app.hwnd, IDNO, None);
        app.command(settings::DISCARD);
        assert_eq!(app.draft.clock.width, app.saved.clock.width);
        std::fs::create_dir_all(&config_path).unwrap();
        app.draft.clock.width = 234;
        answer_prompt(app.hwnd, IDOK, None);
        assert!(!app.finish_settings(true));
        assert!(!app.status.is_empty());
        assert_eq!(app.draft.clock.width, 234);
        std::fs::remove_dir(&config_path).unwrap();
        answer_prompt(app.hwnd, IDOK, None);
        assert!(app.finish_settings(false));
        assert_eq!(config::load(&config_path).unwrap().clock.width, 234);
        DestroyWindow(app.hwnd);
        app.close_panel();
        app.release_resources();
    });
}

#[test]
#[ignore = "Renders hidden native settings controls; set LITETRAY_RENDER_DIR"]
fn render_settings_artifacts() {
    on_isolated_desktop(|| {
        let output = std::path::PathBuf::from(
            std::env::var_os("LITETRAY_RENDER_DIR").expect("explicit render directory"),
        );
        std::fs::create_dir_all(&output).unwrap();
        unsafe {
            let previous_dpi =
                SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            for dark in [false, true] {
                let mut app = app_for_check(dark, 120, &output.join("unused-agenda.json"));
                let english = std::env::var("LITETRAY_RENDER_LANGUAGE").as_deref() == Ok("en");
                if english {
                    for entry in &mut app.organizer.borrow_mut().data.entries {
                        entry.title = match entry.kind {
                            organizer::Kind::Todo => "Read for 30 minutes",
                            organizer::Kind::Event => "Plan next week",
                            organizer::Kind::Birthday => "Alex’s birthday",
                            organizer::Kind::Anniversary => "Anniversary",
                            organizer::Kind::Countdown => "Summer trip",
                            organizer::Kind::Alarm => "Morning alarm",
                        }
                        .into();
                    }
                    app.saved.language = Language::En;
                    app.draft.language = Language::En;
                    app.recreate_resources();
                }
                if std::env::var_os("LITETRAY_RENDER_SOFT").is_some() {
                    app.saved.interface.style = config::InterfaceStyle::SoftSkeuomorphic;
                    app.draft.interface = app.saved.interface.clone();
                    app.recreate_resources();
                }
                if std::env::var_os("LITETRAY_RENDER_CODE").is_some() {
                    app.saved.interface.skin = config::Skin::Code;
                    app.saved.interface.navigation = config::Navigation::Top;
                    app.saved.interface.corners = config::CornerStyle::Square;
                    app.saved.interface.calendar_layout = config::CalendarLayout::Stacked;
                    for item in &mut app.saved.interface.panel_content.0 {
                        item.visible = true;
                    }
                    app.draft.interface = app.saved.interface.clone();
                    app.recreate_resources();
                }
                app.status.clear();
                // Public documentation previews use synthetic data, never the live
                // profile or a network request. Exercise the current hourly UI too.
                app.saved.weather.enabled = true;
                app.saved.weather.latitude = 22.6;
                app.saved.weather.longitude = 114.0;
                app.saved.weather.city = if english {
                    "Shenzhen (sample)"
                } else {
                    "示例 · 深圳"
                }
                .into();
                app.draft.weather = app.saved.weather.clone();
                let now = Utc::now();
                let hour =
                    chrono::DateTime::from_timestamp(now.timestamp() / 3600 * 3600, 0).unwrap();
                app.weather = Some(weather::WeatherResult {
                    weather: Some(weather::Weather {
                        provider: config::Provider::OpenMeteo,
                        city: app.saved.weather.city.clone(),
                        latitude: 22.6,
                        longitude: 114.0,
                        data_at: hour,
                        fetched_at: now,
                        temperature_c: 24.0,
                        feels_like_c: Some(26.0),
                        humidity_percent: Some(68.0),
                        wind_kmh: Some(12.0),
                        wind_degrees: Some(135.0),
                        pressure_hpa: Some(1013.0),
                        visibility_km: Some(20.0),
                        description: "多云".into(),
                        kind: if english {
                            "Sample data"
                        } else {
                            "示例数据"
                        }
                        .into(),
                        days: (0..3)
                            .map(|i| weather::DailyForecast {
                                date: (Local::now().date_naive() + Days::new(i)).to_string(),
                                low_c: 21.0 + i as f64,
                                high_c: 27.0 + i as f64,
                                description: "多云".into(),
                            })
                            .collect(),
                        hourly: (0..24)
                            .map(|i| weather::HourlyForecast {
                                at: hour + chrono::Duration::hours(i),
                                temperature_c: 24.0 + (i % 3) as f64,
                                description: ["多云", "晴", "晴间多云", "小雨"][i as usize % 4]
                                    .into(),
                                precipitation_probability: Some(
                                    [10.0, 0.0, 5.0, 65.0][i as usize % 4],
                                ),
                            })
                            .collect(),
                    }),
                    cached: false,
                    fallback: false,
                    attempts: vec![],
                    cache_error: None,
                });
                let today = Local::now().date_naive();
                let events = if english && (today.month(), today.day()) == (12, 18) {
                    [
                        ("1997", "W3C publishes HTML 4.0"),
                        ("1978", "Third Plenum opens in Beijing"),
                        ("1892", "The Nutcracker premieres"),
                    ]
                } else if (today.month(), today.day()) == (12, 18) {
                    [
                        ("1987", "我国制成第一部完全国产化机器人"),
                        ("1978", "中国共产党十一届三中全会召开"),
                        ("1969", "英国废除死刑"),
                    ]
                } else {
                    [
                        ("1971", "印度和东巴基斯坦达成停火协议"),
                        ("1903", "莱特兄弟的第一架飞机试飞成功"),
                        ("1902", "京师大学堂正式开学"),
                    ]
                };
                let entries = events.map(|(year, title)| history::Entry {
                    year: year.into(),
                    title: title.into(),
                });
                if today.month() == 12 && matches!(today.day(), 17 | 18) {
                    app.receive_history(
                        today.month(),
                        HashMap::from([(today.day(), entries.into())]),
                    );
                }
                for page in 1..PAGES.len() {
                    let (width, height) = (1060, 820);
                    SetWindowPos(
                        app.hwnd,
                        null_mut(),
                        0,
                        0,
                        app.scale(width),
                        app.scale(height),
                        SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER,
                    );
                    app.page = page;
                    app.render();
                    write_window(
                        app.hwnd,
                        &output.join(format!(
                            "settings-{}-{page}.bmp",
                            if dark { "dark" } else { "light" }
                        )),
                    );
                    if matches!(page, 1 | 3 | 6 | 8) {
                        let toggle = |app: &mut App| match page {
                            1 => {
                                app.command(settings::FORMAT_HELP);
                            }
                            3 => {
                                app.command(settings::CREDENTIALS);
                            }
                            _ => {
                                SendMessageW(app.field(agenda::ID), WM_COMMAND, 4201, 0);
                            }
                        };
                        toggle(&mut app);
                        write_window(
                            app.hwnd,
                            &output.join(format!(
                                "settings-{}-{page}-open.bmp",
                                if dark { "dark" } else { "light" }
                            )),
                        );
                        toggle(&mut app);
                    }
                    if page == 1 {
                        let mode = if dark { "dark" } else { "light" };
                        let preview = app.field(widgets::PREVIEW);
                        let mut bounds = RECT::default();
                        GetClientRect(preview, &mut bounds);
                        SetWindowPos(
                            preview,
                            null_mut(),
                            0,
                            0,
                            app.scale(560),
                            bounds.bottom,
                            SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER,
                        );
                        write_window(
                            preview,
                            &output.join(format!("settings-{mode}-taskbar.bmp")),
                        );
                    }
                    if matches!(page, 6 | 8 | 9) || page == compatibility::PAGE {
                        SendMessageW(app.page_host, WM_VSCROLL, SB_BOTTOM as usize, 0);
                        write_window(
                            app.hwnd,
                            &output.join(format!(
                                "settings-{}-{page}-bottom.bmp",
                                if dark { "dark" } else { "light" }
                            )),
                        );
                    }
                    if page == compatibility::PAGE {
                        app.command(compatibility::DETAILS);
                        SendMessageW(app.page_host, WM_VSCROLL, SB_BOTTOM as usize, 0);
                        write_window(
                            app.hwnd,
                            &output.join(format!(
                                "settings-{}-{page}-details.bmp",
                                if dark { "dark" } else { "light" }
                            )),
                        );
                        app.command(compatibility::DETAILS);
                        SendMessageW(app.page_host, WM_VSCROLL, SB_TOP as usize, 0);
                        let original = app.compatibility.snapshot.clone();
                        let mut enabled = app.saved.clone();
                        enabled.tray.clock_enabled = true;
                        enabled.tray.enabled = true;
                        let session = chronotray::taskbar_service::Snapshot {
                            enabled: true,
                            clock_enabled: true,
                            status: chronotray::taskbar_service::Status::Running,
                            reason: None,
                            active: Some(chronotray::taskbar_service::ActiveFeatures {
                                clocks: 2,
                                requested_clocks: 2,
                                tray: Some(true),
                                input: Some(true),
                            }),
                        };
                        app.show_overview(app.compatibility.overview(
                            &enabled,
                            Some(&session),
                            false,
                            false,
                        ));
                        write_window(
                            app.hwnd,
                            &output.join(format!(
                                "settings-{}-{page}-running.bmp",
                                if dark { "dark" } else { "light" }
                            )),
                        );
                        for scenario in ["partial", "unsupported", "failed", "checking"] {
                            let mut sample = compatibility_snapshot_for_check();
                            if matches!(scenario, "partial" | "unsupported") {
                                sample.report.all_profile_images_matched = false;
                                for item in &mut sample.report.features {
                                    if scenario == "unsupported"
                                        || matches!(
                                            item.feature,
                                            chronotray::compatibility::Feature::TrayMirroring
                                                | chronotray::compatibility::Feature::SystemAreas
                                        )
                                    {
                                        item.status = chronotray::compatibility::FeatureStatus::UnsupportedModules;
                                    }
                                }
                            }
                            app.compatibility.snapshot = Some(std::sync::Arc::new(sample));
                            app.compatibility.error = (scenario == "failed")
                                .then(|| "Synthetic display-only scan failure".into());
                            app.compatibility.busy = scenario == "checking";
                            app.sync_compatibility_controls();
                            write_window(
                                app.hwnd,
                                &output.join(format!(
                                    "settings-{}-{page}-{scenario}.bmp",
                                    if dark { "dark" } else { "light" }
                                )),
                            );
                        }
                        app.compatibility.snapshot = original;
                        app.compatibility.error = None;
                        app.compatibility.busy = false;
                        app.sync_compatibility_controls();
                    }
                    if page == 6 {
                        for &tab in organizer_actions(page).iter().filter(|&&tab| tab > 4300) {
                            SendMessageW(app.field(agenda::ID), WM_COMMAND, tab, 0);
                            write_window(
                                app.hwnd,
                                &output.join(format!(
                                    "settings-{}-{page}-tab{tab}.bmp",
                                    if dark { "dark" } else { "light" }
                                )),
                            );
                        }
                    }
                }
                // Consume WM_QUIT posted when destroying the preceding mock settings window.
                if dark {
                    let mut message = MSG::default();
                    while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                        DispatchMessageW(&message);
                    }
                }
                for (name, prompt) in [
                    ("confirm", confirm::Prompt::Close),
                    ("discard", confirm::Prompt::Discard),
                ] {
                    let mode = if dark { "dark" } else { "light" };
                    answer_prompt(
                        app.hwnd,
                        IDCANCEL,
                        Some(output.join(format!("settings-{mode}-{name}.bmp"))),
                    );
                    assert_eq!(confirm::show(&app, prompt), IDCANCEL, "{mode} {name}");
                }
                app.prewarm_panels();
                let popup = app.panel;
                write_window(
                    popup,
                    &output.join(format!(
                        "settings-{}-flyout.bmp",
                        if dark { "dark" } else { "light" }
                    )),
                );
                let calendar = GetDlgItem(popup, dashboard::ID as i32);
                let mode = if dark { "dark" } else { "light" };
                SendMessageW(GetDlgItem(calendar, 1104), BM_CLICK, 0, 0);
                let timers = panel::timer(popup);
                assert!(!timers.is_null());
                write_window(popup, &output.join(format!("settings-{mode}-focus.bmp")));
                SendMessageW(GetDlgItem(timers, 4301), BM_CLICK, 0, 0);
                write_window(
                    popup,
                    &output.join(format!("settings-{mode}-countdown.bmp")),
                );
                SendMessageW(popup, WM_COMMAND, agenda::BACK as usize, 0);
                let mut sample = app.saved.clone();
                sample.weather.city = if english {
                    "Newcastle upon Tyne, United Kingdom"
                } else {
                    "新疆维吾尔自治区 · 克孜勒苏柯尔克孜自治州"
                }
                .into();
                let mut cache = app.weather.clone();
                cache.as_mut().unwrap().cached = true;
                dashboard::update(calendar, &sample, &cache, false);
                SendMessageW(calendar, WM_COMMAND, forecast::DAILY as usize, 0);
                write_window(popup, &output.join(format!("settings-{mode}-offline.bmp")));
                SendMessageW(calendar, WM_COMMAND, forecast::HOURLY as usize, 0);
                sample.weather.enabled = false;
                dashboard::update(calendar, &sample, &None, false);
                write_window(popup, &output.join(format!("settings-{mode}-disabled.bmp")));
                dashboard::update(calendar, &app.saved, &app.weather, false);
                panel::set_detached(popup, true);
                write_window(
                    popup,
                    &output.join(format!(
                        "settings-{}-detached.bmp",
                        if dark { "dark" } else { "light" }
                    )),
                );
                SendMessageW(calendar, WM_COMMAND, 1103, 0);
                write_window(
                    popup,
                    &output.join(format!(
                        "settings-{}-editor.bmp",
                        if dark { "dark" } else { "light" }
                    )),
                );
                app.close_panel();
                DestroyWindow(app.hwnd);
                app.release_resources();
            }
            SetThreadDpiAwarenessContext(previous_dpi);
        }
    });
}

#[test]
#[ignore = "Renders General with a manual proxy on a non-input desktop; set LITETRAY_RENDER_DIR"]
fn render_proxy_settings_artifacts() {
    on_isolated_desktop(|| unsafe {
        let output = std::path::PathBuf::from(std::env::var_os("LITETRAY_RENDER_DIR").unwrap());
        std::fs::create_dir_all(&output).unwrap();
        let previous_dpi = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        for language in [Language::ZhCn, Language::En] {
            for dark in [false, true] {
                let mut app = app_for_check(dark, 120, &output.join("unused-proxy-agenda.json"));
                app.saved.language = language;
                app.draft.language = language;
                app.draft.proxy.mode = config::ProxyMode::Manual;
                app.saved.proxy = app.draft.proxy.clone();
                app.page = proxy_settings::PAGE;
                app.status.clear();
                app.recreate_resources();
                SetWindowPos(
                    app.hwnd,
                    null_mut(),
                    0,
                    0,
                    app.scale(1060),
                    app.scale(820),
                    SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER,
                );
                app.render();
                write_window(
                    app.hwnd,
                    &output.join(format!(
                        "proxy-{}-{}.bmp",
                        if language == Language::En { "en" } else { "zh" },
                        if dark { "dark" } else { "light" }
                    )),
                );
                DestroyWindow(app.hwnd);
                app.release_resources();
            }
        }
        SetThreadDpiAwarenessContext(previous_dpi);
    });
}

#[test]
fn settings_background_forwards_client_drag_in_screen_coordinates() {
    unsafe extern "system" fn capture(
        hwnd: HWND,
        msg: u32,
        w: WPARAM,
        l: LPARAM,
        _: usize,
        data: usize,
    ) -> LRESULT {
        unsafe {
            if msg == WM_NCLBUTTONDOWN && w == HTCAPTION as usize {
                (*(data as *const Cell<Option<LPARAM>>)).set(Some(l));
                return 0;
            }
            DefSubclassProc(hwnd, msg, w, l)
        }
    }
    on_isolated_desktop(|| unsafe {
        let mut app = app_for_check(
            false,
            96,
            &std::env::temp_dir().join("litetray-drag-background-check.json"),
        );
        let seen: Cell<Option<LPARAM>> = Cell::new(None);
        assert_ne!(
            SetWindowSubclass(app.hwnd, Some(capture), 97, &seen as *const _ as usize),
            0
        );
        let drag = |target: HWND, x: i32, y: i32| {
            assert!(!target.is_null());
            let mut point = POINT { x, y };
            ClientToScreen(target, &mut point);
            SendMessageW(target, WM_LBUTTONDOWN, 1, x as isize | ((y as isize) << 16));
            assert_eq!(
                seen.take(),
                Some(point.x as u16 as isize | ((point.y as u16 as isize) << 16))
            );
        };
        for page in [4, 6, 8, 9, appearance_settings::PAGE, settings::PANEL] {
            app.page = page;
            app.render();
            drag(app.hwnd, 8, 90);
            drag(app.page_host, 6, 2);
            if !app.sidebar.is_null() {
                drag(app.sidebar, 2, 2);
            }
            if matches!(page, 6 | 8 | 9) {
                drag(app.field(agenda::ID), 2, 2);
            }
            if page == 6 {
                let list = GetDlgItem(app.field(agenda::ID), 4000);
                let row_height = SendMessageW(list, LB_GETITEMHEIGHT, 0, 0) as i32;
                drag(list, 20, row_height + 24);
                assert_eq!(SendMessageW(list, LB_GETCURSEL, 0, 0), LB_ERR as isize);
            }
        }
        RemoveWindowSubclass(app.hwnd, Some(capture), 97);
        DestroyWindow(app.hwnd);
        app.release_resources();
    });
}

#[test]
fn flyout_edges_stay_fixed_through_timer_and_editing() {
    // Record the first show, before the message pump can hide a bad frame.
    type FirstShow = Cell<Option<(bool, RECT)>>;
    unsafe extern "system" fn watch(
        hwnd: HWND,
        msg: u32,
        w: WPARAM,
        l: LPARAM,
        id: usize,
        data: usize,
    ) -> LRESULT {
        unsafe {
            if msg == WM_PARENTNOTIFY && w as u16 == WM_CREATE as u16 && w >> 16 == id {
                SetWindowSubclass(l as HWND, Some(watch), id, data);
            }
            if msg == WM_SHOWWINDOW && w != 0 && GetDlgCtrlID(hwnd) == id as i32 {
                let first = &*(data as *const FirstShow);
                if first.get().is_none() {
                    let mut rect = RECT::default();
                    GetWindowRect(hwnd, &mut rect);
                    first.set(Some((GetWindowLongPtrW(hwnd, GWLP_USERDATA) != 0, rect)));
                }
            }
            DefSubclassProc(hwnd, msg, w, l)
        }
    }
    on_isolated_desktop(|| unsafe {
        let profile = proxy_checks::Profile::new();
        let mut app = app_for_check(true, 120, &profile.directory.join("agenda.json"));
        let bounds = |hwnd| {
            let mut r = RECT::default();
            assert_ne!(GetWindowRect(hwnd, &mut r), 0);
            (r.left, r.top, r.right, r.bottom)
        };
        for mode in 0..5 {
            let mut interface = config::InterfaceConfig::default();
            match mode {
                1 => interface.calendar_layout = config::CalendarLayout::Stacked,
                2 => interface.panel_content.0.swap(0, 1),
                3 | 4 => {
                    for item in &mut interface.panel_content.0 {
                        item.visible = mode == 3 && item.module == config::PanelModule::Agenda;
                    }
                }
                _ => {}
            }
            app.saved.interface = interface.clone();
            app.draft.interface = interface;
            app.recreate_resources();
            app.prewarm_panels();
            let popup = app.panel;
            panel::open(
                popup,
                popup::Rect {
                    left: 100,
                    top: 800,
                    right: 192,
                    bottom: 840,
                },
                false,
            );
            let calendar = GetDlgItem(popup, dashboard::ID as i32);
            let before = bounds(popup);
            assert_eq!(GetUpdateRect(calendar, null_mut(), 0), 0);
            let timer_show = FirstShow::new(None);
            let editor_show = FirstShow::new(None);
            for (parent, id, first) in [
                (popup, agenda::ID, &timer_show),
                (calendar, quick_agenda::ID, &editor_show),
            ] {
                assert_ne!(
                    SetWindowSubclass(parent, Some(watch), id as usize, first as *const _ as usize),
                    0
                );
            }
            let check_show = |window, first: &FirstShow| {
                let (ready, r) = first.get().expect("missing first show");
                assert!(ready, "mode {mode}: visible before initialization");
                assert_eq!(
                    GetUpdateRect(window, null_mut(), 0),
                    0,
                    "mode {mode}: first paint pending"
                );
                assert_eq!(
                    (r.left, r.top, r.right, r.bottom),
                    bounds(window),
                    "mode {mode}: moved after show"
                );
            };
            let click = |parent, id| {
                let control = GetDlgItem(parent, id);
                assert_ne!(IsWindowVisible(control), 0, "mode {mode}, control {id}");
                SendMessageW(control, BM_CLICK, 0, 0);
                dispatch_settings_requests();
                assert_eq!(bounds(popup), before, "mode {mode}, control {id}");
            };
            click(calendar, 1104);
            let timer = panel::timer(popup);
            check_show(timer, &timer_show);
            let timer_root = GetAncestor(timer, GA_ROOT);
            click(timer, 4301);
            set_text(GetDlgItem(timer, 4120), "draft");
            click(timer, 4300);
            click(calendar, 1104);
            assert!(panel::timer(popup).is_null());
            assert_eq!(IsWindowVisible(timer), 0);
            if timer_root != popup {
                assert_eq!(IsWindowVisible(timer_root), 0);
            }
            click(calendar, 1104);
            assert_eq!(timer, panel::timer(popup));
            click(timer, 4301);
            assert_eq!(window_text(GetDlgItem(timer, 4120)), "draft");
            panel::hide(popup);
            assert_eq!(IsWindowVisible(timer), 0);
            assert_eq!(timer, panel::timer(popup));
            panel::open(
                popup,
                popup::Rect {
                    left: 100,
                    top: 800,
                    right: 192,
                    bottom: 840,
                },
                false,
            );
            assert_eq!(GetUpdateRect(timer, null_mut(), 0), 0);
            click(timer, agenda::BACK as i32);
            assert!(panel::timer(popup).is_null());
            if mode != 4 {
                click(calendar, 1103);
                let editor = panel::card(calendar, quick_agenda::ID);
                check_show(editor, &editor_show);
                set_text(GetDlgItem(editor, 4610), "test event");
                click(calendar, 1104);
                SendMessageW(popup, WM_COMMAND, IDCANCEL as usize, 0);
                assert_eq!(window_text(GetDlgItem(editor, 4610)), "test event");
                assert_eq!(bounds(popup), before);
                click(editor, 4620);
                let mut msg = MSG::default();
                while PeekMessageW(
                    &mut msg,
                    calendar,
                    quick_agenda::CLOSED,
                    quick_agenda::CLOSED,
                    PM_REMOVE,
                ) != 0
                {
                    DispatchMessageW(&msg);
                }
                assert!(!dashboard::editing(calendar));
                assert_eq!(bounds(popup), before);
                assert!(
                    app.organizer
                        .borrow()
                        .data
                        .entries
                        .iter()
                        .any(|e| e.title == "test event")
                );
            }
            panel::hide(popup);
            app.draft.interface.font_size = 18;
            app.draft.interface.calendar_layout = config::CalendarLayout::Stacked;
            app.draft.appearance = Appearance::Light;
            app.recreate_resources();
            assert_ne!(IsWindow(popup), 0);
            assert!(panel::timer(popup).is_null());
            panel::open(
                popup,
                popup::Rect {
                    left: 100,
                    top: 800,
                    right: 192,
                    bottom: 840,
                },
                false,
            );
            assert_eq!(IsWindowVisible(panel::card(popup, agenda::ID)), 0);
            SendMessageW(GetDlgItem(calendar, 1104), BM_CLICK, 0, 0);
            let title = GetDlgItem(panel::timer(popup), 4120);
            assert_ne!(IsWindowVisible(title), 0);
            assert_eq!(window_text(title), "draft");
            app.close_panel();
        }
        DestroyWindow(app.hwnd);
        app.release_resources();
    });
}

#[test]
fn countdown_deletion_clears_vacated_row_and_requires_new_selection() {
    on_isolated_desktop(|| unsafe {
        use chronotray::organizer::Store;
        let directory = std::env::temp_dir().join(format!(
            "litetray-countdowns-{}-{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap()
        ));
        let file = directory.join("agenda.json");
        let mut app = app_for_check(true, 96, &file);
        app.saved.interface.style = config::InterfaceStyle::SoftSkeuomorphic;
        app.saved.interface.skin = config::Skin::Code;
        app.saved.interface.corners = config::CornerStyle::Square;
        app.saved.interface.calendar_layout = config::CalendarLayout::Stacked;
        app.draft = app.saved.clone();
        app.recreate_resources();
        app.render();
        app.prewarm_panels();
        let popup = app.panel;
        let anchor = popup::Rect {
            left: 0,
            top: 0,
            right: 100,
            bottom: 40,
        };
        panel::open(popup, anchor, false);
        let calendar = GetDlgItem(popup, dashboard::ID as i32);
        SendMessageW(GetDlgItem(calendar, 1104), BM_CLICK, 0, 0);
        let view = panel::timer(popup);
        let list = GetDlgItem(view, 4000);
        let click = |id| {
            let button = GetDlgItem(view, id);
            assert_ne!(IsWindowVisible(button), 0, "button {id}");
            SendMessageW(button, BM_CLICK, 0, 0);
            dispatch_settings_requests();
            RedrawWindow(view, null(), null_mut(), RDW_UPDATENOW | RDW_ALLCHILDREN);
        };
        click(4301);
        click(4140);
        click(4122);
        click(4122);
        let ids = || {
            Store::open(&file)
                .data
                .timers
                .into_iter()
                .map(|t| t.id)
                .collect::<Vec<_>>()
        };
        let pair = ids();
        assert_eq!(pair.len(), 2);
        assert_ne!(pair[0], pair[1]);
        let select = |index| {
            let h = SendMessageW(list, LB_GETITEMHEIGHT, 0, 0);
            let point = 24isize | ((h * index + h / 2) << 16);
            SendMessageW(list, WM_LBUTTONDOWN, 1, point);
            SendMessageW(list, WM_LBUTTONUP, 0, point);
            assert_eq!(SendMessageW(list, LB_GETCURSEL, 0, 0), index);
        };
        select(0);
        // Sample the actual list surface, without asking Windows to erase it.
        let second_row_has_text = || {
            let dc = GetDC(list);
            let h = SendMessageW(list, LB_GETITEMHEIGHT, 0, 0) as i32;
            let bg = GetPixel(dc, 5, h + 5);
            let ink = (h + 4..2 * h - 4)
                .step_by(3)
                .any(|y| (12..110).step_by(4).any(|x| GetPixel(dc, x, y) != bg));
            ReleaseDC(list, dc);
            ink
        };
        assert!(second_row_has_text());
        click(4124);
        assert!(
            !second_row_has_text(),
            "the second row still has text after deletion"
        );
        assert_eq!(ids(), vec![pair[1]]);
        assert_eq!(SendMessageW(list, LB_GETCOUNT, 0, 0), 1);
        assert_eq!(
            SendMessageW(list, LB_GETCURSEL, 0, 0),
            LB_ERR as isize,
            "delete silently targeted the remaining countdown"
        );
        assert_eq!(IsWindowVisible(GetDlgItem(view, 4124)), 0);
        SendMessageW(view, WM_COMMAND, 4124, 0);
        assert_eq!(ids(), vec![pair[1]]);
        select(0);
        click(4124);
        assert!(ids().is_empty());
        app.close_panel();
        DestroyWindow(app.hwnd);
        app.release_resources();
        std::fs::remove_file(file).unwrap();
        std::fs::remove_dir(directory).unwrap();
    });
}

#[test]
fn native_agenda_editor_persists_six_types_and_timer_actions() {
    on_isolated_desktop(|| {
        use chronotray::organizer::{Kind, Store};
        unsafe {
            let directory = std::env::temp_dir().join(format!(
                "litetray-ui-{}-{}",
                std::process::id(),
                Utc::now().timestamp_nanos_opt().unwrap()
            ));
            let file = directory.join("agenda.json");
            let mut app = app_for_check(false, 96, &file);
            app.organizer.borrow_mut().data.entries.clear();
            app.page = 8;
            app.render();
            let mut view = app.field(agenda::ID);
            assert_ne!(
                GetWindowLongW(GetDlgItem(view, 4005), GWL_STYLE) as u32 & WS_VISIBLE,
                0
            );
            let kind_choice = |view, index| {
                SendMessageW(GetDlgItem(view, 4200), CB_SETCURSEL, index, 0);
                SendMessageW(
                    view,
                    WM_COMMAND,
                    4200 | ((CBN_SELCHANGE as usize) << 16),
                    GetDlgItem(view, 4200) as isize,
                );
            };
            assert_eq!(
                GetWindowLongW(GetDlgItem(view, 4000), GWL_STYLE) as u32 & WS_VISIBLE,
                0
            );
            assert!(GetDlgItem(view, 4011).is_null());
            assert_eq!(window_text(GetDlgItem(view, 4200)), "日程");
            assert_eq!(window_text(GetDlgItem(view, 4015)), "准时");
            SetWindowTextW(GetDlgItem(view, 4010), wide("未保存的日程").as_ptr());
            kind_choice(view, 0);
            SetWindowTextW(GetDlgItem(view, 4010), wide("未保存的待办").as_ptr());
            kind_choice(view, 1);
            assert_eq!(window_text(GetDlgItem(view, 4010)), "未保存的日程");
            kind_choice(view, 0);
            assert_eq!(window_text(GetDlgItem(view, 4010)), "未保存的待办");
            for (index, kind) in Kind::ALL.into_iter().enumerate() {
                if kind == Kind::Alarm {
                    assert_eq!(SendMessageW(GetDlgItem(view, 4000), LB_GETCOUNT, 0, 0), 5);
                    app.page = 6;
                    app.render();
                    view = app.field(agenda::ID);
                    assert_eq!(window_text(GetDlgItem(view, 4013)), "08:00");
                    assert_eq!(window_text(GetDlgItem(view, 4014)), "每天");
                    let repeat = GetDlgItem(view, 4014);
                    SendMessageW(repeat, CB_SETCURSEL, 0, 0);
                    SendMessageW(
                        view,
                        WM_COMMAND,
                        4014 | ((CBN_SELCHANGE as usize) << 16),
                        repeat as isize,
                    );
                    assert_ne!(
                        GetWindowLongW(GetDlgItem(view, 4012), GWL_STYLE) as u32 & WS_VISIBLE,
                        0
                    );
                    assert_eq!(window_text(GetDlgItem(view, 4015)), "准时");
                }
                SendMessageW(view, WM_COMMAND, 4001, 0);
                if kind != Kind::Alarm {
                    kind_choice(view, index);
                }
                assert_eq!(
                    GetWindowLongW(GetDlgItem(view, 4021), GWL_STYLE) as u32 & WS_VISIBLE,
                    0
                );
                assert!(window_text(GetDlgItem(view, 4023)).contains(kind.label()));
                SetWindowTextW(
                    GetDlgItem(view, 4010),
                    wide(&format!("测试{}", kind.label())).as_ptr(),
                );
                SetWindowTextW(
                    GetDlgItem(view, 4012),
                    wide(&(Local::now().date_naive() + Days::new(1)).to_string()).as_ptr(),
                );
                SendMessageW(view, WM_COMMAND, 4020, 0);
                assert_ne!(
                    GetWindowLongW(GetDlgItem(view, 4021), GWL_STYLE) as u32 & WS_VISIBLE,
                    0
                );
                assert_ne!(IsWindowEnabled(GetDlgItem(view, 4021)), 0);
                assert_eq!(
                    app.organizer.borrow().data.entries.len(),
                    index + 1,
                    "{}",
                    window_text(GetDlgItem(view, 4022))
                );
            }
            let restored = Store::open(&file);
            assert!(restored.error.is_none());
            assert_eq!(restored.data.entries.len(), 6);
            let list = GetDlgItem(view, 4000);
            let mut row = RECT::default();
            assert_ne!(
                SendMessageW(list, LB_GETITEMRECT, 0, &mut row as *mut RECT as isize),
                LB_ERR as isize
            );
            let switch = (row.right - 24) as isize | (((row.bottom + row.top) as isize / 2) << 16);
            SetWindowTextW(GetDlgItem(view, 4010), wide("闹钟编辑中").as_ptr());
            SendMessageW(list, WM_LBUTTONDOWN, 1, switch);
            assert!(!Store::open(&file).data.entries[5].enabled);
            assert_eq!(SendMessageW(GetDlgItem(view, 4018), BM_GETCHECK, 0, 0), 0);
            assert_eq!(window_text(GetDlgItem(view, 4010)), "闹钟编辑中");
            SendMessageW(list, WM_LBUTTONDOWN, 1, switch);
            assert!(Store::open(&file).data.entries[5].enabled);
            assert_eq!(Store::open(&file).data.entries[5].title, "测试闹钟");
            app.page = 9;
            app.render();
            let view = app.field(agenda::ID);
            let visible =
                |id| GetWindowLongW(GetDlgItem(view, id), GWL_STYLE) as u32 & WS_VISIBLE != 0;
            assert!(visible(4110));
            for id in [4100, 4102, 4103, 4121, 4122, 4300, 4301] {
                assert!(GetDlgItem(view, id).is_null());
            }
            SetWindowTextW(GetDlgItem(view, 4110), wide("0").as_ptr());
            SendMessageW(view, WM_COMMAND, 4104, 0);
            assert!(visible(4110));
            SetWindowTextW(GetDlgItem(view, 4110), wide("32").as_ptr());
            SendMessageW(view, WM_COMMAND, 4104, 0);
            assert!(visible(4110));
            assert_eq!(app.organizer.borrow().data.focus.work, 32);
            app.prewarm_panels();
            let popup = app.panel;
            let anchor = popup::Rect {
                left: 0,
                top: 0,
                right: 100,
                bottom: 40,
            };
            panel::open(popup, anchor, false);
            let calendar = GetDlgItem(popup, dashboard::ID as i32);
            let click = |parent, id| {
                let button = GetDlgItem(parent, id);
                assert_ne!(IsWindowVisible(button), 0, "button {id} should be visible");
                SendMessageW(button, BM_CLICK, 0, 0);
                dispatch_settings_requests();
                assert_eq!(IsWindowVisible(app.hwnd), 0, "button {id} opened settings");
            };
            click(calendar, 1104);
            let view = panel::timer(popup);
            let visible = |id| IsWindowVisible(GetDlgItem(view, id)) != 0;
            assert_eq!(window_text(GetDlgItem(view, 4100)), "32:00");
            click(view, 4301);
            assert!(!visible(4000) && !visible(4105));
            assert!(!visible(4123) && !visible(4124));
            click(view, 4142);
            assert_eq!(window_text(GetDlgItem(view, 4121)), "15");
            click(view, 4122);
            assert!(visible(4123) && visible(4124));
            assert_eq!(app.organizer.borrow().data.timers[0].title, "计时器");
            assert!(app.organizer.borrow().data.timers[0].due.is_some());
            click(view, 4123);
            assert!(app.organizer.borrow().data.timers[0].due.is_none());
            click(view, 4123);
            assert!(app.organizer.borrow().data.timers[0].due.is_some());
            set_text(GetDlgItem(view, 4120), "未提交的名称");
            click(view, 4300);
            assert!(!visible(4103) && visible(4105));
            click(view, 4102);
            assert!(visible(4103));
            assert_eq!(Store::open(&file).data.timers.len(), 2);
            panel::hide(popup);
            panel::open(popup, anchor, false);
            assert!(visible(4103));
            click(view, 4102);
            assert!(Store::open(&file).data.timers[1].due.is_none());
            click(view, 4102);
            assert!(Store::open(&file).data.timers[1].due.is_some());
            click(view, 4103);
            assert_eq!(Store::open(&file).data.timers.len(), 1);
            click(view, agenda::BACK as i32);
            assert!(panel::timer(popup).is_null());
            click(calendar, 1104);
            let view = panel::timer(popup);
            click(view, 4301);
            assert_eq!(window_text(GetDlgItem(view, 4120)), "未提交的名称");
            click(view, 4124);
            assert!(Store::open(&file).data.timers.is_empty());
            click(view, agenda::BACK as i32);
            assert_ne!(IsWindowVisible(calendar), 0);
            app.close_panel();
            app.page = 6;
            app.render();
            let view = app.field(agenda::ID);
            let visible =
                |id| GetWindowLongW(GetDlgItem(view, id), GWL_STYLE) as u32 & WS_VISIBLE != 0;
            assert_eq!(window_text(GetDlgItem(view, 4010)), "闹钟编辑中");
            SendMessageW(view, WM_COMMAND, 4303, 0);
            let choose_tone = |tone| {
                SendMessageW(GetDlgItem(view, 4400), CB_SETCURSEL, tone, 0);
                SendMessageW(
                    view,
                    WM_COMMAND,
                    4400 | ((CBN_SELCHANGE as usize) << 16),
                    GetDlgItem(view, 4400) as isize,
                );
            };
            choose_tone(0);
            SendMessageW(view, WM_COMMAND, 4404, 0);
            assert!(!visible(4401) && !visible(4403) && !visible(4406));
            // A local WAV also works on CI hosts without Windows' bundled Media
            // files. This exercises selection/persistence without playing audio.
            let sound_file = directory.join("test.wav");
            std::fs::write(&sound_file, b"RIFF\x24\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\0\0\0\0").unwrap();
            choose_tone(11);
            assert!(visible(4401) && visible(4403));
            SetWindowTextW(
                GetDlgItem(view, 4401),
                wide(&sound_file.to_string_lossy()).as_ptr(),
            );
            SetWindowTextW(GetDlgItem(view, 4402), wide("45").as_ptr());
            choose_tone(1);
            assert!(!visible(4401) && !visible(4403));
            choose_tone(11);
            SendMessageW(view, WM_COMMAND, 4405, 0);
            let restored = Store::open(&file);
            assert!(restored.error.is_none());
            assert_eq!(restored.data.sound.tone, 11);
            assert_eq!(
                restored.data.sound.custom_file,
                sound_file.to_string_lossy()
            );
            assert_eq!(restored.data.sound.seconds, 45);
            DestroyWindow(app.hwnd);
            app.release_resources();
            std::fs::remove_file(file).unwrap();
            std::fs::remove_file(sound_file).unwrap();
            std::fs::remove_dir(directory).unwrap();
        }
    });
}

#[test]
fn organizer_pages_fit_the_viewport_without_page_scrollbars() {
    on_isolated_desktop(|| unsafe {
        let mut app = app_for_check(
            true,
            96,
            &std::env::temp_dir().join("litetray-layout-check-unused.json"),
        );
        for (page, height) in [(6, 820), (8, 820), (9, 820), (6, 920), (8, 920), (9, 920)] {
            SetWindowPos(
                app.hwnd,
                null_mut(),
                0,
                0,
                app.scale(1060),
                app.scale(height),
                SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER,
            );
            app.page = page;
            app.render();
            let mut viewport: RECT = std::mem::zeroed();
            let mut editor: RECT = std::mem::zeroed();
            GetClientRect(app.page_host, &mut viewport);
            GetClientRect(app.field(agenda::ID), &mut editor);
            SendMessageW(app.page_host, WM_VSCROLL, SB_BOTTOM as usize, 0);
            let mut origin: RECT = std::mem::zeroed();
            GetWindowRect(app.field(agenda::ID), &mut origin);
            MapWindowPoints(
                null_mut(),
                app.page_host,
                &mut origin as *mut _ as *mut POINT,
                2,
            );
            assert_eq!(origin.top, 0, "a fitted page must ignore outer scrolling");
            let fits = editor.bottom <= viewport.bottom;
            if !fits {
                DestroyWindow(app.hwnd);
                app.release_resources();
            }
            assert!(
                fits,
                "page {page} content height {} exceeds viewport {}",
                editor.bottom, viewport.bottom
            );
            assert_eq!(
                GetWindowLongW(app.page_host, GWL_STYLE) as u32 & WS_VSCROLL,
                0
            );
            for &tab in organizer_actions(page) {
                let view = app.field(agenda::ID);
                SendMessageW(view, WM_COMMAND, tab, 0);
                let mut child = GetWindow(view, GW_CHILD);
                while !child.is_null() {
                    if GetWindowLongW(child, GWL_STYLE) as u32 & WS_VISIBLE != 0 {
                        let mut r: RECT = std::mem::zeroed();
                        GetWindowRect(child, &mut r);
                        MapWindowPoints(null_mut(), view, &mut r as *mut _ as *mut POINT, 2);
                        assert!(
                            r.top >= 0
                                && r.bottom <= editor.bottom
                                && r.left >= 0
                                && r.right <= editor.right,
                            "page {page}, tab {tab}, height {height}, control {} extends outside viewport: [{},{},{},{}] / [{},{}]",
                            GetDlgCtrlID(child),
                            r.left,
                            r.top,
                            r.right,
                            r.bottom,
                            editor.right,
                            editor.bottom
                        );
                    }
                    child = GetWindow(child, GW_HWNDNEXT);
                }
            }
        }
        DestroyWindow(app.hwnd);
        app.release_resources();
    });
}

#[test]
fn inline_draft_survives_hidden_flyout_theme_refresh_and_failed_save() {
    on_isolated_desktop(|| {
        unsafe {
            let mut app = app_for_check(
                false,
                96,
                &std::env::temp_dir().join("litetray-inline-unused.json"),
            );
            app.prewarm_panels();
            let popup = app.panel_cache[0];
            let view = GetDlgItem(popup, dashboard::ID as i32);
            SendMessageW(view, WM_COMMAND, 1103, 0);
            let editor = GetDlgItem(view, quick_agenda::ID as i32);
            let title = GetDlgItem(editor, 4610);
            set_text(title, "未保存的弹层草稿");
            panel::hide(popup);
            app.draft.appearance = Appearance::Dark;
            app.recreate_resources();
            assert_ne!(
                IsWindow(popup),
                0,
                "theme refresh must preserve an editing flyout"
            );
            assert_eq!(
                GetDlgItem(
                    GetDlgItem(popup, dashboard::ID as i32),
                    quick_agenda::ID as i32
                ),
                editor
            );
            assert_eq!(window_text(title), "未保存的弹层草稿");
            let count = app.organizer.borrow().data.entries.len();
            app.organizer.borrow_mut().error = Some("日程文件读取失败，原文件已保留".into());
            SendMessageW(editor, WM_COMMAND, 4620, 0);
            assert_eq!(app.organizer.borrow().data.entries.len(), count);
            assert_eq!(window_text(title), "未保存的弹层草稿");
            assert!(dashboard::editing(view));
            // Esc dismisses the editor first, including in a detached popup.
            panel::set_detached(popup, true);
            SendMessageW(popup, WM_COMMAND, IDCANCEL as usize, 0);
            let mut message: MSG = std::mem::zeroed();
            while PeekMessageW(
                &mut message,
                view,
                quick_agenda::CLOSED,
                quick_agenda::CLOSED,
                PM_REMOVE,
            ) != 0
            {
                DispatchMessageW(&message);
            }
            assert!(!dashboard::editing(view));
            assert!(panel::detached(popup));
            assert_eq!(IsWindowVisible(popup), 0);
            app.close_panel();
            DestroyWindow(app.hwnd);
            app.release_resources();
            assert_external_foreground();
        }
    });
}

#[test]
fn device_notifications_preserve_open_calendar_until_display_layout_changes() {
    on_isolated_desktop(|| unsafe {
        struct ProfileGuard {
            directory: std::path::PathBuf,
            parent: std::path::PathBuf,
            previous: Option<std::ffi::OsString>,
        }
        impl Drop for ProfileGuard {
            fn drop(&mut self) {
                // This runs only in the dedicated child process, including
                // assertion unwinding, so test logging never uses the profile.
                unsafe {
                    if let Some(previous) = &self.previous {
                        std::env::set_var("LITETRAY_DATA_DIR", previous);
                    } else {
                        std::env::remove_var("LITETRAY_DATA_DIR");
                    }
                }
                if let Ok(resolved) = std::fs::canonicalize(&self.directory)
                    && resolved == self.directory
                    && resolved.parent() == Some(self.parent.as_path())
                {
                    // Check the resolved absolute target immediately before
                    // recursively removing only this test-created directory.
                    let _ = std::fs::remove_dir_all(resolved);
                }
            }
        }
        assert!(std::env::var_os("LITETRAY_ISOLATED_SETTINGS_TEST").is_some());
        let parent = std::fs::canonicalize(std::env::temp_dir()).unwrap();
        let directory = parent.join(format!(
            "litetray-panel-device-{}-{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap()
        ));
        std::fs::create_dir(&directory).unwrap();
        let directory = std::fs::canonicalize(directory).unwrap();
        assert_eq!(directory.parent(), Some(parent.as_path()));
        let profile = ProfileGuard {
            directory,
            parent,
            previous: std::env::var_os("LITETRAY_DATA_DIR"),
        };
        std::env::set_var("LITETRAY_DATA_DIR", &profile.directory);
        let mut app = app_for_check(false, 96, &profile.directory.join("agenda.json"));
        app.render();
        app.monitor_snapshot = displays::collect();
        assert!(!app.monitor_snapshot.displays.is_empty());
        app.prewarm_panels();
        let hwnd = app.hwnd;
        let popup = app.panel_cache[0];
        app.panel = popup;
        ShowWindow(popup, SW_SHOWNOACTIVATE);
        let view = GetDlgItem(popup, dashboard::ID as i32);
        STATE.with(|state| *state.borrow_mut() = Some(app));

        // Replay the actual notification/timer path, including a nested
        // message while settings holds App. No shell service or tray icon is
        // registered by this fixture, and only its own windows receive it.
        STATE.with(|state| {
            let _held = state.borrow_mut();
            SendMessageW(hwnd, WM_DEVICECHANGE, DBT_DEVNODES_CHANGED as usize, 0);
            SendMessageW(hwnd, WM_TIMER, 2, 0);
        });
        SendMessageW(hwnd, WM_TIMER, 2, 0);
        assert_ne!(
            IsWindowVisible(popup),
            0,
            "device noise closed the calendar"
        );
        assert_eq!(GetDlgItem(popup, dashboard::ID as i32), view);
        assert_eq!(
            STATE.with(|state| state.borrow().as_ref().unwrap().panel),
            popup
        );

        // Windows broadcasts settings changes alongside device notifications.
        // An open calendar must survive both the broadcast and an already
        // queued prewarm, including while the next clock click is in progress.
        let mut bounds = RECT::default();
        GetWindowRect(popup, &mut bounds);
        let anchor = popup::Rect {
            left: bounds.left,
            right: bounds.left + 80,
            top: bounds.top,
            bottom: bounds.top + 40,
        };
        panel::open(popup, anchor, false);
        for message in [
            WM_SETTINGCHANGE,
            WM_THEMECHANGED,
            WM_DWMCOLORIZATIONCOLORCHANGED,
        ] {
            SendMessageW(hwnd, message, 0, 0);
            SendMessageW(hwnd, WM_PREPARE_PANELS, 0, 0);
            assert_ne!(
                IsWindowVisible(popup),
                0,
                "broadcast {message} closed the calendar"
            );
            assert_eq!(GetDlgItem(popup, dashboard::ID as i32), view);
            let mut current = RECT::default();
            GetWindowRect(popup, &mut current);
            assert_eq!((current.left, current.top), (bounds.left, bounds.top));
        }
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            let app = state.as_mut().unwrap();
            assert_eq!(app.panel, popup);
            app.show_panel_at(anchor, PanelOrigin::TaskbarClock);
            assert_eq!(
                IsWindowVisible(popup),
                0,
                "the next release must close the calendar"
            );
            ShowWindow(popup, SW_SHOWNOACTIVATE);
        });

        // A changed work area must still rebuild the attached layout, even
        // when the only available notification was the generic device event.
        STATE.with(|state| {
            state
                .borrow_mut()
                .as_mut()
                .unwrap()
                .monitor_snapshot
                .displays[0]
                .work[3] -= 1;
        });
        SendMessageW(hwnd, WM_DEVICECHANGE, DBT_DEVNODES_CHANGED as usize, 0);
        SendMessageW(hwnd, WM_TIMER, 2, 0);
        assert_eq!(IsWindow(popup), 0, "changed work area retained stale panel");

        // Display and power events explicitly invalidate caches even if the
        // same geometry returns. A later soft event cannot clear that intent.
        for (message, value) in [
            (WM_DISPLAYCHANGE, 0),
            (WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC as usize),
        ] {
            let popup = STATE.with(|state| {
                let mut state = state.borrow_mut();
                let app = state.as_mut().unwrap();
                app.prewarm_panels();
                let popup = app.panel_cache[0];
                app.panel = popup;
                ShowWindow(popup, SW_SHOWNOACTIVATE);
                popup
            });
            STATE.with(|state| {
                let _held = state.borrow_mut();
                SendMessageW(hwnd, message, value, 0);
                SendMessageW(hwnd, WM_DEVICECHANGE, DBT_DEVNODES_CHANGED as usize, 0);
                SendMessageW(hwnd, WM_TIMER, 2, 0);
            });
            SendMessageW(hwnd, WM_TIMER, 2, 0);
            assert_eq!(
                IsWindow(popup),
                0,
                "hard notification lost while App was borrowed"
            );
        }
        STATE.with(|state| {
            let mut app = state.borrow_mut().take().unwrap();
            app.close_panel();
            DestroyWindow(hwnd);
            app.release_resources();
        });
        RoUninitialize();
        assert_external_foreground();
        let events = std::fs::read_to_string(profile.directory.join("taskbar-events.log")).unwrap();
        assert!(events.contains(&format!("pid={} ", std::process::id())));
        assert!(events.contains("devices changed: WM_DEVICECHANGE"));
        eprintln!("isolated panel notification log pid={}", std::process::id());
        let directory = profile.directory.clone();
        drop(profile);
        assert!(!directory.exists(), "isolated profile was not removed");
    });
}

#[test]
fn hidden_calendar_cache_reuses_controls_and_tracks_new_anchor() {
    on_isolated_desktop(|| unsafe {
        let mut app = app_for_check(
            false,
            96,
            &std::env::temp_dir().join("litetray-panel-cache-unused.json"),
        );

        let cold = Instant::now();
        app.prewarm_panels();
        let cold = cold.elapsed();
        assert!(!app.panel_cache.is_empty());
        let panel = app.panel_cache[0];
        let view = GetDlgItem(panel, dashboard::ID as i32);
        let date = GetDlgItem(view, 1000);
        assert!(!date.is_null());
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(
            MonitorFromWindow(panel, MONITOR_DEFAULTTONEAREST),
            &mut info,
        );
        let anchor = popup::Rect {
            left: info.rcWork.right - 180,
            top: info.rcWork.bottom,
            right: info.rcWork.right - 100,
            bottom: info.rcWork.bottom + 40,
        };
        let mut samples = vec![];
        for _ in 0..100 {
            let start = Instant::now();
            assert_eq!(
                app.prepare_panel_at(anchor, PanelOrigin::TaskbarClock),
                Some(panel)
            );
            dashboard::update(view, &app.saved, &app.weather, false);
            samples.push(start.elapsed().as_micros());
            assert_eq!(GetDlgItem(view, 1000), date);
            assert_eq!(IsWindowVisible(panel), 0);
        }
        let expected = popup::place(
            anchor,
            popup::Rect {
                left: info.rcWork.left,
                top: info.rcWork.top,
                right: info.rcWork.right,
                bottom: info.rcWork.bottom,
            },
            GetDpiForWindow(panel).max(96),
        )
        .unwrap();
        let mut bounds: RECT = std::mem::zeroed();
        GetWindowRect(panel, &mut bounds);
        assert_eq!(
            (bounds.left, bounds.top),
            (expected.rect.left, expected.rect.top)
        );
        samples.sort();
        eprintln!(
            "calendar prewarm={:.2}ms; cached prepare/update p95={}us",
            cold.as_secs_f64() * 1000.,
            samples[95]
        );
        assert!(samples[95] < 50_000);
        assert_external_foreground();
        app.close_panel();
        assert_eq!(IsWindow(panel), 0);
        DestroyWindow(app.hwnd);
        app.release_resources();
    });
}

#[test]
fn opening_focus_bounce_does_not_hide_calendar_and_popup_is_topmost() {
    on_isolated_desktop(|| {
        unsafe {
            let mut app = app_for_check(
                false,
                96,
                &std::env::temp_dir().join("litetray-panel-focus-unused.json"),
            );
            app.prewarm_panels();
            let panel = app.panel;
            assert!(
                GetWindow(panel, GW_OWNER).is_null(),
                "calendar moved the settings owner"
            );
            assert_eq!(
                panel::host(GetDlgItem(panel, dashboard::ID as i32)),
                app.hwnd
            );
            // Visible-style lifecycle test stays outside every desktop and never
            // asks for foreground, focus or physical input.
            SetWindowPos(
                panel,
                null_mut(),
                -30000,
                -30000,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );

            SendMessageW(panel, WM_ACTIVATE, WA_INACTIVE as usize, 0);
            let visible = IsWindowVisible(panel) != 0;
            let topmost = GetWindowLongW(panel, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0;
            assert_external_foreground();
            app.close_panel();
            DestroyWindow(app.hwnd);
            app.release_resources();
            assert!(
                visible,
                "a delayed opening deactivation immediately hid the new calendar"
            );
            assert!(topmost, "the taskbar popup must be topmost");
        }
    });
}

#[test]
fn outside_presses_dismiss_attached_panels_without_closing_owned_or_detached_views() {
    on_isolated_desktop(|| unsafe {
        let input_owner = || {
            use windows_sys::Win32::UI::Input::{GetRegisteredRawInputDevices, RAWINPUTDEVICE};
            let mut devices = [RAWINPUTDEVICE::default(); 8];
            let mut count = devices.len() as u32;
            let read = GetRegisteredRawInputDevices(
                devices.as_mut_ptr(),
                &mut count,
                size_of::<RAWINPUTDEVICE>() as u32,
            );
            assert_ne!(read, u32::MAX);
            devices[..read as usize]
                .iter()
                .find(|d| d.usUsagePage == 1 && d.usUsage == 2)
                .map_or(null_mut(), |d| d.hwndTarget)
        };
        let mut app = app_for_check(
            false,
            96,
            &std::env::temp_dir().join("litetray-panel-press-unused.json"),
        );
        app.prewarm_panels();
        let popup = app.panel;
        let mut bounds: RECT = std::mem::zeroed();
        GetWindowRect(popup, &mut bounds);
        let anchor = popup::Rect {
            left: bounds.right - 100,
            top: bounds.bottom + 10,
            right: bounds.right,
            bottom: bounds.bottom + 50,
        };
        let outside = POINT {
            x: bounds.left - 30,
            y: bounds.top + 40,
        };
        let inside = POINT {
            x: bounds.left + 100,
            y: bounds.top + 100,
        };
        let foreground = GetForegroundWindow();
        for button in [1, 4, 16, 64, 256] {
            panel::open(popup, anchor, false);
            assert_eq!(
                input_owner(),
                popup,
                "visible panel must receive real raw-input messages"
            );
            // No waiting for grace or a foreground change: even a fast click
            // in the already-active app / blank desktop must dismiss.
            panel::pointer_down(
                popup,
                outside,
                button,
                windows_sys::Win32::System::SystemInformation::GetTickCount64() as u32,
            );
            assert_eq!(
                IsWindowVisible(popup),
                0,
                "outside button {button} kept the flyout open"
            );
            assert!(
                input_owner().is_null(),
                "hidden panel must stop observing input"
            );
        }
        panel::open(popup, anchor, false);
        let now = windows_sys::Win32::System::SystemInformation::GetTickCount64() as u32;
        panel::pointer_down(popup, outside, 1, now.wrapping_sub(1000));
        assert_ne!(
            IsWindowVisible(popup),
            0,
            "old queued input dismissed a newly opened panel"
        );
        panel::pointer_down(popup, inside, 1, now);
        assert_ne!(
            IsWindowVisible(popup),
            0,
            "inside click dismissed the panel"
        );

        let owned_class = wide("LiteTray.OwnedInputFixture");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(DefWindowProcW),
            hInstance: GetModuleHandleW(null()),
            lpszClassName: owned_class.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        let owned = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            owned_class.as_ptr(),
            wide("Owned dropdown fixture").as_ptr(),
            WS_POPUP,
            outside.x - 10,
            outside.y - 10,
            20,
            20,
            popup,
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!owned.is_null());
        SetWindowPos(
            owned,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        assert_eq!(
            WindowFromPoint(outside),
            owned,
            "interactive owned popup must receive this point"
        );
        panel::pointer_down(
            popup,
            outside,
            1,
            windows_sys::Win32::System::SystemInformation::GetTickCount64() as u32,
        );
        assert_ne!(
            IsWindowVisible(popup),
            0,
            "owned popup is part of the expanded panel"
        );
        DestroyWindow(owned);

        let clock = POINT {
            x: anchor.left + 20,
            y: anchor.top + 10,
        };
        panel::pointer_down(
            popup,
            clock,
            1,
            windows_sys::Win32::System::SystemInformation::GetTickCount64() as u32,
        );
        assert_ne!(
            IsWindowVisible(popup),
            0,
            "clock left down must leave the release toggle in charge"
        );
        panel::pointer_down(
            popup,
            clock,
            16,
            windows_sys::Win32::System::SystemInformation::GetTickCount64() as u32,
        );
        assert_eq!(
            IsWindowVisible(popup),
            0,
            "middle mute outside the panel should dismiss it"
        );

        panel::open(popup, anchor, false);
        panel::set_detached(popup, true);
        assert!(
            input_owner().is_null(),
            "detached panel must stop observing input"
        );
        for button in [1, 4, 16, 64, 256] {
            panel::pointer_down(
                popup,
                outside,
                button,
                windows_sys::Win32::System::SystemInformation::GetTickCount64() as u32,
            );
        }
        SendMessageW(popup, WM_ACTIVATE, WA_INACTIVE as usize, app.hwnd as isize);
        assert_ne!(IsWindowVisible(popup), 0, "detached panel must remain open");
        assert_eq!(GetForegroundWindow(), foreground);
        app.close_panel();
        DestroyWindow(app.hwnd);
        app.release_resources();
    });
}

#[test]
fn clock_regression_first_and_cached_toggles_keep_each_monitors_margin() {
    on_isolated_desktop(|| unsafe {
        let mut app = app_for_check(
            false,
            96,
            &std::env::temp_dir().join("litetray-clock-monitors.json"),
        );
        if std::env::var_os("LITETRAY_SETTINGS_PROFILE_CHECK").is_some() {
            app.saved.interface.skin = config::Skin::Code;
            app.saved.interface.corners = config::CornerStyle::Square;
            app.saved.interface.calendar_layout = config::CalendarLayout::Stacked;
            for item in &mut app.saved.interface.panel_content.0 {
                item.visible = true;
            }
            app.draft.interface = app.saved.interface.clone();
            app.recreate_resources();
        }
        app.prewarm_panels();
        let mut monitors = Vec::new();
        for &panel in &app.panel_cache {
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let monitor = MonitorFromWindow(panel, MONITOR_DEFAULTTONEAREST);
            assert_ne!(GetMonitorInfoW(monitor, &mut info), 0);
            monitors.push((monitor, info.rcWork));
        }
        assert!(!monitors.is_empty());
        app.close_panel();
        for (monitor, work) in monitors {
            let mut first = None;
            for (index, offset) in [12, 12, 52, 52].into_iter().enumerate() {
                let anchor = popup::Rect {
                    left: work.right - offset - 120,
                    top: work.bottom,
                    right: work.right - offset,
                    bottom: work.bottom + 40,
                };
                app.show_panel_at(anchor, PanelOrigin::TaskbarClock);
                let panel = app.panel;
                assert_eq!(MonitorFromWindow(panel, MONITOR_DEFAULTTONEAREST), monitor);
                assert_eq!(*first.get_or_insert(panel), panel);
                assert_eq!(IsWindowVisible(panel) != 0, index % 2 == 0);
                let mut bounds = RECT::default();
                assert_ne!(GetWindowRect(panel, &mut bounds), 0);
                let dpi = interface::layout_dpi(GetDpiForWindow(panel).max(96));
                assert_eq!(work.right - bounds.right, (10 * dpi / 96) as i32);
                assert!(
                    bounds.top >= work.top
                        && bounds.bottom <= work.bottom
                        && bounds.left >= work.left
                );
                let view = GetDlgItem(panel, dashboard::ID as i32);
                let mut client = RECT::default();
                assert_ne!(GetClientRect(view, &mut client), 0);
                let geometry = dashboard::Layout::current();
                eprintln!(
                    "flyout={}x{} logical={}x{} scale={:.3}",
                    client.right,
                    client.bottom,
                    geometry.width,
                    geometry.height,
                    geometry.scale(client)
                );
                eprintln!(
                    "monitor left={} dpi={dpi} offset={offset} margin={} visible={}",
                    work.left,
                    work.right - bounds.right,
                    IsWindowVisible(panel)
                );
            }
        }
        app.close_panel();
        DestroyWindow(app.hwnd);
        app.release_resources();
    });
}

#[test]
fn clock_regression_focus_change_between_down_and_release_closes_once() {
    on_isolated_desktop(|| unsafe {
        let mut app = app_for_check(
            false,
            96,
            &std::env::temp_dir().join("litetray-clock-toggle.json"),
        );
        app.prewarm_panels();
        let popup = app.panel;
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        assert_ne!(
            GetMonitorInfoW(
                MonitorFromWindow(popup, MONITOR_DEFAULTTONEAREST),
                &mut info
            ),
            0
        );
        let anchor = popup::Rect {
            left: info.rcWork.right - 160,
            top: info.rcWork.bottom,
            right: info.rcWork.right - 40,
            bottom: info.rcWork.bottom + 40,
        };
        panel::open(popup, anchor, false);
        std::thread::sleep(Duration::from_millis(270));
        panel::pointer_down(
            popup,
            POINT {
                x: anchor.right - 1,
                y: anchor.top,
            },
            1,
            windows_sys::Win32::System::SystemInformation::GetTickCount64() as u32,
        );
        SendMessageW(popup, WM_ACTIVATE, WA_INACTIVE as usize, app.hwnd as isize);
        app.show_panel_at(anchor, PanelOrigin::TaskbarClock);
        assert_eq!(IsWindowVisible(popup), 0, "release reopened the calendar");

        // Explorer can move the clock while the calendar is open. Reproduce
        // the 52 px shift observed on 22000.318 on the isolated desktop.
        let class = wide("Shell_TrayWnd");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(DefWindowProcW),
            hInstance: GetModuleHandleW(null()),
            lpszClassName: class.as_ptr(),
            ..Default::default()
        };
        assert_ne!(RegisterClassW(&wc), 0);
        let bar = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            class.as_ptr(),
            null(),
            WS_POPUP,
            info.rcWork.right - 360,
            info.rcWork.bottom - 48,
            360,
            48,
            null_mut(),
            null_mut(),
            wc.hInstance,
            null(),
        );
        assert!(!bar.is_null());
        ShowWindow(bar, SW_SHOWNOACTIVATE);
        let old = popup::Rect {
            left: info.rcWork.right - 332,
            right: info.rcWork.right - 92,
            top: info.rcWork.bottom - 48,
            bottom: info.rcWork.bottom,
        };
        let shifted = popup::Rect {
            left: old.left + 52,
            right: old.right + 52,
            ..old
        };
        let press = |x| {
            panel::open(popup, old, false);
            let point = POINT {
                x,
                y: old.bottom - 4,
            };
            assert_eq!(WindowFromPoint(point), bar);
            panel::pointer_down(
                popup,
                point,
                1,
                windows_sys::Win32::System::SystemInformation::GetTickCount64() as u32,
            );
        };
        press(old.right + 22);
        app.show_panel_at(shifted, PanelOrigin::TaskbarClock);
        assert_eq!(
            IsWindowVisible(popup),
            0,
            "shifted clock reopened the calendar"
        );

        // A neighboring icon or an area vacated by the clock sends no toggle.
        for x in [old.right + 66, old.left + 10] {
            press(x);
            std::thread::sleep(Duration::from_millis(350));
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, popup, WM_TIMER, WM_TIMER, PM_REMOVE) != 0 {
                DispatchMessageW(&msg);
            }
            assert_eq!(IsWindowVisible(popup), 0, "tray click kept calendar open");
        }
        DestroyWindow(bar);
        app.close_panel();
        DestroyWindow(app.hwnd);
        app.release_resources();
    });
}

#[test]
fn about_icon_composites_cleanly_over_liquid_glass_without_gray_halo() {
    on_isolated_desktop(|| unsafe {
        let path = std::env::temp_dir().join("litetray-about-icon-glass-unused.json");
        for dark in [false, true] {
            let mut app = app_for_check(dark, 96, &path);
            app.saved.interface.style = config::InterfaceStyle::LiquidGlass;
            app.saved.interface.palette = config::Palette::Ink;
            app.saved.interface.transparency = 100;
            app.saved.interface.card_clarity = 100;
            app.draft.interface = app.saved.interface.clone();
            app.recreate_resources();
            // Simulate glass active even on headless/isolated desktop if DWM
            // backdrop is unavailable, by setting the glass backdrop prop when needed.
            let backdrop_prop = wide("LiteTray.GlassBackdrop");
            if !interface::glass_active(app.hwnd) {
                SetPropW(app.hwnd, backdrop_prop.as_ptr(), 1usize as HANDLE);
            }
            assert!(interface::glass_active(app.hwnd));
            app.page = 5;
            app.render();

            let icon_hwnd = app
                .children
                .iter()
                .copied()
                .find(|&child| {
                    let mut class = [0u16; 32];
                    let len = GetClassNameW(child, class.as_mut_ptr(), class.len() as i32);
                    String::from_utf16_lossy(&class[..len.max(0) as usize])
                        .eq_ignore_ascii_case("STATIC")
                        && GetWindowLongW(child, GWL_STYLE) as u32 & 0x1f == SS_ICON as u32
                })
                .expect("about page must contain SS_ICON control");

            let mut bounds = RECT::default();
            GetClientRect(icon_hwnd, &mut bounds);
            let w = bounds.right - bounds.left;
            let h = bounds.bottom - bounds.top;
            assert!(w >= 64 && h >= 64, "unexpected icon bounds {w}x{h}");

            // Render SS_ICON via WM_PRINTCLIENT into a 32-bit DIB.
            let mem = CreateCompatibleDC(null_mut());
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = null_mut();
            let bmp = CreateDIBSection(mem, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            assert!(!bmp.is_null() && !bits.is_null());
            let old = SelectObject(mem, bmp);
            SendMessageW(icon_hwnd, WM_PRINTCLIENT, mem as usize, PRF_CLIENT as isize);
            GdiFlush();

            let pixels = std::slice::from_raw_parts(bits.cast::<u8>(), (w * h * 4) as usize);

            // Compute expected glass backdrop pixel for theme.surface on settings page.
            let theme = design::Theme::new(dark);
            let mut expected_bg = [
                ((theme.surface >> 16) & 255) as u8,
                ((theme.surface >> 8) & 255) as u8,
                (theme.surface & 255) as u8,
                0u8,
            ];
            interface::glass_preview(&mut expected_bg, 1, false);

            for (cx, cy) in [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)] {
                let idx = ((cy * w + cx) * 4) as usize;
                let px = [pixels[idx], pixels[idx + 1], pixels[idx + 2], pixels[idx + 3]];
                assert_eq!(
                    px, expected_bg,
                    "dark={dark} corner ({cx},{cy}) must match glass backdrop {expected_bg:?}, got {px:?}"
                );
            }

            // Verify interior icon pixels are fully opaque (alpha == 255) and drawn.
            let center_idx = (((h / 2) * w + (w / 2)) * 4) as usize;
            let center = [
                pixels[center_idx],
                pixels[center_idx + 1],
                pixels[center_idx + 2],
                pixels[center_idx + 3],
            ];
            assert_eq!(
                center[3], 255,
                "dark={dark} icon center pixel must be opaque, got {center:?}"
            );
            let opaque_count = pixels.chunks_exact(4).filter(|p| p[3] == 255).count();
            assert!(
                opaque_count > (w * h) as usize / 2,
                "dark={dark} expected majority opaque icon pixels, got {opaque_count}/{}",
                w * h
            );
            // Every pixel must maintain valid premultiplied BGRA invariant (c <= a).
            for (i, p) in pixels.chunks_exact(4).enumerate() {
                assert!(
                    p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3],
                    "dark={dark} pixel {i} violates premultiplied alpha: {p:?}"
                );
            }

            SelectObject(mem, old);
            DeleteObject(bmp);
            DeleteDC(mem);
            DestroyWindow(app.hwnd);
            app.release_resources();
        }
    });
}


#[test]
fn attached_calendar_dismisses_when_an_outside_window_is_activated() {
    on_isolated_desktop(|| unsafe {
        let mut app = app_for_check(
            false,
            96,
            &std::env::temp_dir().join("litetray-panel-outside-unused.json"),
        );
        app.prewarm_panels();
        let popup = app.panel;
        let outside = CreateWindowExW(
            WS_EX_NOACTIVATE,
            wide("STATIC").as_ptr(),
            wide("Outside application fixture").as_ptr(),
            WS_POPUP,
            -30000,
            -30000,
            20,
            20,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!outside.is_null());
        let anchor = popup::Rect {
            left: 0,
            top: 0,
            right: 80,
            bottom: 40,
        };
        panel::open(popup, anchor, false);
        std::thread::sleep(Duration::from_millis(270));
        // A fast outside click may already be released before the 50ms
        // sampler runs. Deactivation still names its new active window.
        SendMessageW(popup, WM_ACTIVATE, WA_INACTIVE as usize, outside as isize);
        let remained_open = IsWindowVisible(popup) != 0;
        app.close_panel();
        DestroyWindow(outside);
        DestroyWindow(app.hwnd);
        app.release_resources();
        assert!(
            !remained_open,
            "clicking an outside window left the attached calendar open"
        );
    });
}

#[test]
fn detached_calendar_keeps_its_position_and_lifetime_until_close() {
    on_isolated_desktop(|| unsafe {
        let mut app = app_for_check(
            false,
            96,
            &std::env::temp_dir().join("litetray-panel-detach-unused.json"),
        );
        app.prewarm_panels();
        let popup = app.panel;
        let view = GetDlgItem(popup, dashboard::ID as i32);

        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(
            MonitorFromWindow(popup, MONITOR_DEFAULTTONEAREST),
            &mut info,
        );
        let anchor = popup::Rect {
            left: info.rcWork.right - 100,
            top: info.rcWork.bottom,
            right: info.rcWork.right,
            bottom: info.rcWork.bottom + 1,
        };
        SetWindowPos(
            popup,
            HWND_TOPMOST,
            -30000,
            -30000,
            0,
            0,
            SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        SendMessageW(popup, WM_COMMAND, panel::DETACH as usize, 0);
        assert!(panel::detached(popup));
        assert_eq!(
            GetWindowLongW(GetDlgItem(view, panel::DETACH as i32), GWL_STYLE) as u32 & WS_VISIBLE,
            0
        );
        assert_ne!(
            GetWindowLongW(GetDlgItem(view, panel::CLOSE as i32), GWL_STYLE) as u32 & WS_VISIBLE,
            0
        );
        for _ in 0..100 {
            SendMessageW(popup, WM_ACTIVATE, WA_INACTIVE as usize, 0);
            SendMessageW(popup, WM_KEYDOWN, VK_ESCAPE as usize, 0);
        }
        assert_ne!(IsWindowVisible(popup), 0);
        let point = ((-29970i32 as u16 as usize) << 16) | (-29970i32 as u16 as usize);
        assert_eq!(
            SendMessageW(popup, WM_NCHITTEST, 0, point as isize),
            HTCAPTION as isize
        );
        assert_eq!(
            SendMessageW(view, WM_NCHITTEST, 0, point as isize),
            HTTRANSPARENT as isize
        );
        let attached = app
            .prepare_panel_at(anchor, PanelOrigin::TaskbarClock)
            .unwrap();
        assert_ne!(attached, popup);
        app.hide_panel();
        app.recreate_resources();
        assert_ne!(IsWindow(popup), 0);
        assert_ne!(IsWindowVisible(popup), 0);
        assert!(panel::detached(popup));
        let mut r: RECT = std::mem::zeroed();
        GetWindowRect(popup, &mut r);
        assert_eq!((r.left, r.top), (-30000, -30000));
        SetWindowPos(
            popup,
            HWND_TOPMOST,
            -29950,
            -29950,
            0,
            0,
            SWP_NOSIZE | SWP_NOACTIVATE,
        );
        GetWindowRect(popup, &mut r);
        assert_eq!((r.left, r.top), (-29950, -29950));
        SendMessageW(popup, WM_COMMAND, panel::CLOSE as usize, 0);
        assert_eq!(IsWindowVisible(popup), 0);
        assert!(!panel::detached(popup));
        assert_external_foreground();
        app.close_panel();
        DestroyWindow(app.hwnd);
        app.release_resources();
    });
}

#[test]
fn settings_edit_controls_render_cleanly_disabled_and_while_typing() {
    on_isolated_desktop(|| unsafe {
        let path = std::env::temp_dir().join("litetray-edit-glass-check-unused.json");
        for style in [
            config::InterfaceStyle::LiquidGlass,
            config::InterfaceStyle::RefinedNative,
        ] {
            for dark in [false, true] {
                let mut app = app_for_check(dark, 96, &path);
                app.saved.interface.style = style;
                app.saved.interface.palette = config::Palette::Ink;
                app.saved.interface.transparency = 100;
                app.saved.interface.card_clarity = 100;
                app.draft.interface = app.saved.interface.clone();
                app.recreate_resources();
                if style == config::InterfaceStyle::LiquidGlass && !interface::glass_active(app.hwnd)
                {
                    SetPropW(
                        app.hwnd,
                        wide("LiteTray.GlassBackdrop").as_ptr(),
                        1usize as HANDLE,
                    );
                }
                app.page = time_sync_settings::PAGE;
                app.render();

                let edit = *app
                    .fields
                    .get(&time_sync_settings::CUSTOM_SERVER)
                    .expect("time sync page must contain custom server edit");
                assert_eq!(IsWindowEnabled(edit), 0, "custom server edit starts disabled");

                // Disabled EDIT sends WM_CTLCOLORSTATIC; parent must return the
                // edit field brush (not surface/window background).
                let probe_dc = CreateCompatibleDC(null_mut());
                let brush = SendMessageW(
                    GetParent(edit),
                    WM_CTLCOLORSTATIC,
                    probe_dc as usize,
                    edit as isize,
                );
                DeleteDC(probe_dc);
                assert_eq!(
                    brush, app.edit_background as isize,
                    "style={style:?} dark={dark} disabled EDIT WM_CTLCOLORSTATIC must return edit_background"
                );

                let theme = design::Theme::new(dark);
                let mut expected_field = [
                    ((theme.field >> 16) & 255) as u8,
                    ((theme.field >> 8) & 255) as u8,
                    (theme.field & 255) as u8,
                    0u8,
                ];
                if style == config::InterfaceStyle::LiquidGlass {
                    interface::glass_preview(&mut expected_field, 1, false);
                }

                let capture_edit = |target: HWND| -> (i32, i32, Vec<u8>) {
                    let mut bounds = RECT::default();
                    GetClientRect(target, &mut bounds);
                    let w = bounds.right - bounds.left;
                    let h = bounds.bottom - bounds.top;
                    assert!(w > 40 && h >= 12, "unexpected edit bounds {w}x{h}");
                    let mem = CreateCompatibleDC(null_mut());
                    let info = BITMAPINFO {
                        bmiHeader: BITMAPINFOHEADER {
                            biSize: size_of::<BITMAPINFOHEADER>() as u32,
                            biWidth: w,
                            biHeight: -h,
                            biPlanes: 1,
                            biBitCount: 32,
                            ..Default::default()
                        },
                        ..Default::default()
                    };
                    let mut bits = null_mut();
                    let bmp =
                        CreateDIBSection(mem, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
                    assert!(!bmp.is_null() && !bits.is_null());
                    let old = SelectObject(mem, bmp);
                    SendMessageW(target, WM_PRINTCLIENT, mem as usize, PRF_CLIENT as isize);
                    GdiFlush();
                    let bytes = std::slice::from_raw_parts(bits.cast::<u8>(), (w * h * 4) as usize)
                        .to_vec();
                    SelectObject(mem, old);
                    DeleteObject(bmp);
                    DeleteDC(mem);
                    (w, h, bytes)
                };

                let assert_clean_pixels = |phase: &str, w: i32, h: i32, pixels: &[u8]| {
                    // Check right-edge background pixels (away from left-aligned text).
                    for (cx, cy) in [(w - 1, 0), (w - 2, h / 2), (w - 1, h - 1), (0, 0)] {
                        let idx = ((cy * w + cx) * 4) as usize;
                        let px = [
                            pixels[idx],
                            pixels[idx + 1],
                            pixels[idx + 2],
                            pixels[idx + 3],
                        ];
                        if style == config::InterfaceStyle::LiquidGlass {
                            assert_eq!(
                                px, expected_field,
                                "style={style:?} dark={dark} phase={phase} ({cx},{cy}) must match glass field {expected_field:?}, got {px:?}"
                            );
                        } else {
                            assert_eq!(
                                &px[..3],
                                &expected_field[..3],
                                "style={style:?} dark={dark} phase={phase} ({cx},{cy}) must match opaque field {:?}, got {:?}",
                                &expected_field[..3],
                                &px[..3]
                            );
                        }
                    }
                    if style == config::InterfaceStyle::LiquidGlass {
                        for (i, p) in pixels.chunks_exact(4).enumerate() {
                            assert!(
                                p[3] >= expected_field[3],
                                "style={style:?} dark={dark} phase={phase} pixel {i} dropped alpha below field glass: {p:?} < {}",
                                expected_field[3]
                            );
                            assert!(
                                p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3],
                                "style={style:?} dark={dark} phase={phase} pixel {i} violates premultiplied alpha: {p:?}"
                            );
                        }
                    }
                    let drawn = pixels
                        .chunks_exact(4)
                        .filter(|p| p[..3] != expected_field[..3])
                        .count();
                    assert!(
                        drawn > 0,
                        "style={style:?} dark={dark} phase={phase} expected visible text/cue pixels"
                    );
                };

                // 1. Disabled empty edit with cue banner.
                let (w, h, pixels) = capture_edit(edit);
                assert_clean_pixels("disabled-cue", w, h, &pixels);

                // 2. Disabled edit with text.
                SetWindowTextW(edit, wide("ntp.tencent.com").as_ptr());
                let (w, h, pixels) = capture_edit(edit);
                assert_clean_pixels("disabled-text", w, h, &pixels);

                // 3. Enabled edit while focusing, typing (WM_CHAR), scrolling, and drag-selecting.
                SetWindowTextW(edit, wide("").as_ptr());
                EnableWindow(edit, 1);
                ShowWindow(app.hwnd, SW_SHOW);
                SetFocus(edit);
                let mut caret_start = POINT::default();
                GetCaretPos(&mut caret_start);
                for ch in "ntp.tencent.com".encode_utf16() {
                    SendMessageW(edit, WM_CHAR, ch as usize, 1);
                }
                assert_eq!(window_text(edit), "ntp.tencent.com");
                let mut caret_after = POINT::default();
                GetCaretPos(&mut caret_after);
                let (w, h, pixels) = capture_edit(edit);
                assert_clean_pixels("enabled-typing", w, h, &pixels);

                // Drag-select across the typed text using WM_LBUTTONDOWN -> WM_MOUSEMOVE -> WM_LBUTTONUP.
                let y_mid = (h / 2) as usize;
                let down_l = ((y_mid & 0xffff) << 16) | (12usize & 0xffff);
                let move_l = ((y_mid & 0xffff) << 16) | (90usize & 0xffff);
                SendMessageW(edit, WM_LBUTTONDOWN, 0x0001, down_l as isize);
                SendMessageW(edit, WM_MOUSEMOVE, 0x0001, move_l as isize);
                SendMessageW(edit, WM_LBUTTONUP, 0, move_l as isize);
                let mut sel_start: u32 = 0;
                let mut sel_end: u32 = 0;
                SendMessageW(
                    edit,
                    EM_GETSEL,
                    &mut sel_start as *mut u32 as usize,
                    &mut sel_end as *mut u32 as isize,
                );
                assert!(
                    sel_end > sel_start,
                    "style={style:?} dark={dark} drag selection must select text, got {sel_start}..{sel_end}"
                );
                let (w, h, pixels) = capture_edit(edit);
                assert_clean_pixels("enabled-drag-select", w, h, &pixels);

                // Long text typing (> edit width) must still scroll horizontally and keep caret inside bounds.
                SetWindowTextW(edit, wide("").as_ptr());
                for _ in 0..140 {
                    SendMessageW(edit, WM_CHAR, b'a' as usize, 1);
                }
                let pos0 = SendMessageW(edit, EM_POSFROMCHAR, 0, 0) as i32 as i16;
                let mut caret_long = POINT::default();
                GetCaretPos(&mut caret_long);
                assert!(
                    pos0 < 0,
                    "style={style:?} dark={dark} long text must scroll horizontally (char 0 x={pos0}, edit_w={w})"
                );
                assert!(
                    caret_long.x <= w,
                    "style={style:?} dark={dark} caret must remain inside edit bounds: {} > {w}",
                    caret_long.x
                );
                // Clicking an unfocused edit must still grant focus cleanly under WM_SETREDRAW(0/1).
                SetFocus(app.hwnd);
                assert_ne!(GetFocus(), edit);
                SendMessageW(edit, WM_LBUTTONDOWN, 0x0001, down_l as isize);
                SendMessageW(edit, WM_LBUTTONUP, 0, down_l as isize);
                assert_eq!(
                    GetFocus(),
                    edit,
                    "style={style:?} dark={dark} clicking edit must focus it"
                );
                assert!(
                    caret_after.x > caret_start.x,
                    "style={style:?} dark={dark} caret must advance when typing: ({},{}) -> ({},{})",
                    caret_start.x, caret_start.y, caret_after.x, caret_after.y
                );

                DestroyWindow(app.hwnd);
                app.release_resources();
            }
        }
    });
}

#[test]
fn settings_close_releases_and_rebuilds_cache_when_enabled() {
    on_isolated_desktop(|| unsafe {
        let path = std::env::temp_dir().join("litetray-cache-release-unused.json");
        for language in [Language::ZhCn, Language::En] {
            i18n::set_language(language);
            let mut app = app_for_check(false, 96, &path);
            assert!(app.saved.release_settings_cache_on_close);
            app.page = 4;
            app.render();
            let mut failures = vec![];
            audit_native_layout(
                app.hwnd,
                &format!("page4 cache-release language={language:?}"),
                &mut failures,
            );
            assert!(failures.is_empty(), "{}", failures.join("\n"));
            assert!(app.checked(settings::RELEASE_SETTINGS_CACHE));
            // Visit kept pages so settings_cache becomes populated.
            app.command(NAV + 1);
            app.command(NAV + 7);
            app.command(NAV + 4);
            assert!(
                !app.settings_cache.is_empty(),
                "navigating kept pages should populate settings_cache"
            );
            let hwnd = app.hwnd;
            STATE.with(|s| *s.borrow_mut() = Some(app));
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);

            // Closing with option enabled releases cached pages and active page_host.
            SendMessageW(hwnd, WM_CLOSE, 0, 0);
            assert_eq!(IsWindowVisible(hwnd), 0);
            STATE.with(|s| {
                let app = s.borrow();
                let app = app.as_ref().unwrap();
                assert!(
                    app.settings_cache.is_empty(),
                    "closing with cache release enabled must clear settings_cache"
                );
                assert!(
                    app.page_host.is_null(),
                    "closing with cache release enabled must release page_host"
                );
            });

            // Reopening via WM_SHOW_SETTINGS rebuilds the current page cleanly.
            SendMessageW(hwnd, WM_SHOW_SETTINGS, 0, 0);
            STATE.with(|s| {
                let mut state = s.borrow_mut();
                let app = state.as_mut().unwrap();
                assert!(
                    !app.page_host.is_null(),
                    "reopening settings must rebuild page_host"
                );
                assert_eq!(app.page, 4);
                assert!(app.checked(settings::RELEASE_SETTINGS_CACHE));
                // Disable option, navigate to cache pages, and verify close keeps them.
                SendMessageW(
                    app.field(settings::RELEASE_SETTINGS_CACHE),
                    BM_SETCHECK,
                    BST_UNCHECKED as usize,
                    0,
                );
                app.collect_page().unwrap();
                assert!(!app.draft.release_settings_cache_on_close);
                app.saved.release_settings_cache_on_close = false;
                app.command(NAV + 1);
                app.command(NAV + 4);
                assert!(!app.settings_cache.is_empty());
            });

            SendMessageW(hwnd, WM_CLOSE, 0, 0);
            STATE.with(|s| {
                let mut app = s.borrow_mut().take().unwrap();
                assert!(
                    !app.settings_cache.is_empty(),
                    "closing with cache release disabled must keep settings_cache"
                );
                assert!(
                    !app.page_host.is_null(),
                    "closing with cache release disabled must keep page_host"
                );
                DestroyWindow(hwnd);
                app.release_resources();
            });
        }
        i18n::set_language(Language::System);
    });
}

#[test]
fn background_idle_trim_runs_and_cancels_on_show() {
    on_isolated_desktop(|| unsafe {
        let path = std::env::temp_dir().join("litetray-idle-trim-unused.json");
        let app = app_for_check(false, 96, &path);
        assert!(app.saved.release_settings_cache_on_close);
        assert!(app.page_host.is_null());
        let hwnd = app.hwnd;
        assert_eq!(IsWindowVisible(hwnd), 0);
        STATE.with(|s| *s.borrow_mut() = Some(app));

        // Background startup prewarms panels and schedules IDLE_TRIM_TIMER while hidden.
        SendMessageW(hwnd, WM_PREPARE_PANELS, 0, 0);
        SendMessageW(hwnd, WM_TIMER, IDLE_TRIM_TIMER, 0);
        STATE.with(|s| {
            let app = s.borrow();
            let app = app.as_ref().unwrap();
            assert!(
                app.page_host.is_null(),
                "idle trim must not instantiate hidden settings page"
            );
            assert!(
                !app.panel_cache.is_empty(),
                "idle trim must keep prewarmed panels intact"
            );
        });

        // Showing settings cancels any pending idle trim and builds page_host cleanly.
        SendMessageW(hwnd, WM_PREPARE_PANELS, 0, 0);
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        STATE.with(|s| {
            let mut app = s.borrow_mut().take().unwrap();
            assert!(
                !app.page_host.is_null(),
                "showing settings after idle trim must build page_host"
            );
            DestroyWindow(hwnd);
            app.release_resources();
        });
    });
}


