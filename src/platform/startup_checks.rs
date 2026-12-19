use super::*;
use crate::registry_test_support as registry;

#[test]
#[ignore = "temporarily registers an isolated logon task with the local Task Scheduler"]
fn logon_task_migrates_updates_and_removes_only_its_installation() {
    registry::in_child(|| {
        let registry = registry::CurrentUser::new();
        with_scheduler(|scheduler| unsafe {
            scheduler.name = BSTR::from(format!(
                "LiteTray.Test.{}.{}",
                std::process::id(),
                chrono::Utc::now().timestamp_nanos_opt().unwrap()
            ));
            assert!(scheduler.existing()?.is_none());
            struct Cleanup<'a>(&'a Scheduler);
            impl Drop for Cleanup<'_> {
                fn drop(&mut self) {
                    unsafe {
                        let _ = self.0.folder.DeleteTask(&self.0.name, 0);
                    }
                }
            }
            let _cleanup = Cleanup(scheduler);
            let root = std::env::temp_dir()
                .join(scheduler.name.to_string())
                .join("中文 测试 & 1");
            let old = root.join(r"versions\old\LiteTray.exe");
            let new = root.join(r"versions\new\ChronoTray.exe");
            let other = root.join(r"portable\versions\other\LiteTray.exe");
            scheduler.update(Change::Upgrade, &old)?;
            assert!(scheduler.existing()?.is_none());
            registry.write_string(
                RUN,
                "LiteTray",
                &format!(r#""{}" --background"#, old.display()),
            );
            scheduler.update(Change::Upgrade, &new)?;
            assert!(registry.string(RUN, "LiteTray").is_none());
            let task = scheduler.existing()?.unwrap();
            assert_eq!(
                task_command(&task)?,
                (new.display().to_string(), ARGUMENTS.into())
            );
            let xml = task.Xml()?.to_string();
            assert!(xml.contains("<LogonTrigger>"));
            assert!(!xml.contains("<Delay>") || xml.contains("<Delay>PT0S</Delay>"));
            assert!(xml.contains("<LogonType>InteractiveToken</LogonType>"));
            assert!(xml.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
            assert!(xml.contains("<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>"));
            assert!(xml.contains("<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>"));
            let account = format!(
                r"{}\{}",
                scheduler.service.ConnectedDomain()?,
                scheduler.service.ConnectedUser()?
            );
            let ids: Vec<_> = xml
                .split("<UserId>")
                .skip(1)
                .map(|field| field.split('<').next().unwrap())
                .collect();
            assert_eq!(ids.len(), 2);
            for id in ids {
                assert!(
                    id == scheduler.sid || id.eq_ignore_ascii_case(&account),
                    "unexpected principal or logon trigger user"
                );
            }
            task.SetEnabled(false.into())?;
            scheduler.update(Change::Upgrade, &old)?;
            assert!(!scheduler.existing()?.unwrap().Enabled()?.as_bool());
            assert_eq!(
                task_command(&scheduler.existing()?.unwrap())?.0,
                old.display().to_string()
            );
            scheduler.update(Change::Set(true), &old)?;
            assert!(scheduler.existing()?.unwrap().Enabled()?.as_bool());
            registry.write_string(
                RUN,
                "LiteTray",
                &format!(r#""{}" --background"#, other.display()),
            );
            scheduler.update(Change::Uninstall, &other)?;
            assert!(scheduler.existing()?.is_some());
            assert!(registry.string(RUN, "LiteTray").is_none());
            registry.write_string(
                RUN,
                "LiteTray",
                &format!(r#""{}" --background"#, other.display()),
            );
            scheduler.update(Change::Uninstall, &new)?;
            assert!(scheduler.existing()?.is_none());
            assert!(registry.string(RUN, "LiteTray").is_some());
            scheduler.update(Change::Set(true), &new)?;
            scheduler.update(Change::Set(true), &new)?;
            assert!(scheduler.existing()?.unwrap().Enabled()?.as_bool());
            scheduler.update(Change::Set(false), &new)?;
            scheduler.update(Change::Set(false), &new)?;
            assert!(scheduler.existing()?.is_none());
            let old_run = format!(r#""{}" --background"#, old.display());
            registry.write_string(RUN, "LiteTray", &old_run);
            let invalid_path = Path::new("");
            assert!(scheduler.update(Change::Upgrade, invalid_path).is_err());
            assert_eq!(
                registry.string(RUN, "LiteTray").as_deref(),
                Some(old_run.as_str())
            );
            assert!(scheduler.existing()?.is_none());
            scheduler.update(Change::Uninstall, &new)?;
            assert!(registry.string(RUN, "LiteTray").is_none());
            Ok(())
        })
        .unwrap();
    });
}
