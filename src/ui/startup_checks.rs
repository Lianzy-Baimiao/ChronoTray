use super::*;

struct Profile {
    directory: std::path::PathBuf,
    parent: std::path::PathBuf,
    previous: Option<std::ffi::OsString>,
}
impl Drop for Profile {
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

#[test]
fn saving_startup_repairs_enabled_registration_and_rolls_back_on_write_error() {
    visual_checks::on_isolated_desktop(|| unsafe {
        let parent = std::fs::canonicalize(std::env::temp_dir()).unwrap();
        let directory = parent.join(format!(
            "litetray-startup-save-{}-{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap()
        ));
        std::fs::create_dir(&directory).unwrap();
        let profile = Profile {
            directory,
            parent,
            previous: std::env::var_os("LITETRAY_DATA_DIR"),
        };
        std::env::set_var("LITETRAY_DATA_DIR", &profile.directory);
        let mut app =
            visual_checks::app_for_check(false, 96, &profile.directory.join("agenda.json"));
        app.saved.start_with_windows = true;
        app.draft.start_with_windows = true;
        app.page = 4;
        app.render();
        assert!(app.checked(502));

        let changes = RefCell::new(Vec::new());
        let register = |enabled| {
            changes.borrow_mut().push(enabled);
            Ok(())
        };
        app.save_with_startup(register).unwrap();
        assert_eq!(*changes.borrow(), [true]);
        assert!(
            config::load(&profile.directory.join("config.json"))
                .unwrap()
                .start_with_windows
        );

        SendMessageW(app.field(502), BM_SETCHECK, BST_UNCHECKED as usize, 0);
        let config = profile.directory.join("config.json");
        std::fs::remove_file(&config).unwrap();
        std::fs::create_dir(&config).unwrap();
        assert!(app.save_with_startup(register).is_err());
        assert_eq!(*changes.borrow(), [true, false, true]);
        std::fs::remove_dir(&config).unwrap();
        app.save_with_startup(register).unwrap();
        assert_eq!(*changes.borrow(), [true, false, true, false]);
        assert!(!config::load(&config).unwrap().start_with_windows);
        DestroyWindow(app.hwnd);
        app.release_resources();
    });
}
