use super::*;

#[test]
fn startup_update_is_optional_and_keeps_failure_on_about_page() {
    visual_checks::on_isolated_desktop(|| unsafe {
        let profile = proxy_checks::Profile::new();
        let mut app =
            visual_checks::app_for_check(true, 96, &profile.directory.join("agenda.json"));
        app.render();
        let original = app.status.clone();
        app.saved.updates.check_on_startup = false;
        app.start_update(UpdateTrigger::Startup);
        assert!(!app.update_busy);
        app.saved.updates.check_on_startup = true;
        app.draft.updates.check_on_startup = true;
        app.update_busy = true;
        app.tx
            .send(Event::Update(
                UpdateTrigger::Startup,
                Err("HTTP 429".into()),
            ))
            .unwrap();
        app.receive();
        assert_eq!(app.status, original);
        app.command(NAV + 5);
        assert_eq!(app.text(608), "HTTP 429");
        app.command(NAV + cloud_settings::PAGE as u16);
        assert!(app.text(STATUS).is_empty());
        app.command(NAV + 5);
        assert_eq!(app.text(608), "HTTP 429");
        app.start_update(UpdateTrigger::Startup);
        assert!(!app.update_busy);
        app.update_busy = true;
        app.command(NAV + cloud_settings::PAGE as u16);
        app.set_status("Cloud");
        app.tx
            .send(Event::Update(UpdateTrigger::Manual, Err("HTTP 403".into())))
            .unwrap();
        app.receive();
        assert_eq!(app.text(STATUS), "Cloud");
        app.command(NAV + 5);
        assert_eq!(app.text(608), "HTTP 403");
        DestroyWindow(app.hwnd);
        app.release_resources();
    });
}

#[test]
fn release_matching_the_settings_version_is_already_up_to_date() {
    struct CurrentRelease;
    impl http::JsonHttp for CurrentRelease {
        fn get(&self, url: &str, _: &[(&str, &str)]) -> Result<http::JsonResponse, String> {
            let displayed_version = UI_REVISION.strip_prefix("开发版 ").unwrap();
            let tag = format!("v{displayed_version}");
            Ok(http::JsonResponse {
                status: 200,
                value: if url.contains("/releases?") {
                    serde_json::json!([{
                        "draft": false,
                        "tag_name": tag,
                        "html_url": format!("https://github.com/Lianzy-Baimiao/LiteTray/releases/tag/{tag}")
                    }])
                } else {
                    serde_json::json!([{"name": tag}])
                },
                etag: None,
            })
        }
    }
    let result = update::check_current(&CurrentRelease, &config::UpdateConfig::default()).unwrap();
    assert!(
        matches!(&result, UpdateStatus::UpToDate { current } if UI_REVISION.ends_with(current)),
        "Settings displays {UI_REVISION}, but checking that same release reports: {}",
        result.text()
    );
}
