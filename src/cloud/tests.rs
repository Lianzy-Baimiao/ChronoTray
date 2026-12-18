use super::*;
use crate::organizer::Kind;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::{NaiveDate, NaiveTime, Utc};
use serde_json::json;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::PathBuf,
    thread,
    time::Duration,
};

fn settings() -> Settings {
    Settings {
        address: "https://dav.example.org/private/".into(),
        username: "sync-user".into(),
        ..Settings::default()
    }
}
fn item(kind: Kind, title: &str) -> Entry {
    let mut entry = Entry::new(kind, NaiveDate::from_ymd_opt(2027, 3, 2).unwrap());
    entry.title = title.into();
    entry.time = NaiveTime::from_hms_opt(12, 30, 0);
    entry.notes = "notes\n备注".into();
    entry
}
struct Device {
    config: Config,
    data: Organizer,
    base: Baseline,
}
impl Device {
    fn new(name: &str) -> Self {
        Self {
            config: Config {
                cloud: settings(),
                ..Default::default()
            },
            data: Organizer::default(),
            base: Baseline {
                device: hash(name),
                preferences: None,
                entries: Entries::new(),
            },
        }
    }
    fn merge(&mut self, remote: &mut Document) -> usize {
        let (file, result) = merge::plan(&self.config, &self.data, &self.base, remote).unwrap();
        *remote = Document::parse(&serde_json::to_vec(&file).unwrap()).unwrap();
        self.base = result.base;
        self.data = result.data;
        self.config = result.after;
        result.conflicts
    }
}
#[test]
fn two_devices_keep_numeric_ids_and_sync_edits_and_deletes_for_all_kinds() {
    let mut a = Device::new("A");
    let mut b = Device::new("B");
    let mut doc = Document::default();
    for kind in Kind::ALL {
        a.data.put(item(kind, kind.label())).unwrap();
    }
    b.data.put(item(Kind::Todo, "local")).unwrap();
    b.data
        .start_timer("private timer", 10, false, Utc::now())
        .unwrap();
    a.merge(&mut doc);
    b.merge(&mut doc);
    a.merge(&mut doc);
    assert_eq!(a.data.entries.len(), 7);
    assert!(a.data.timers.is_empty());
    assert_eq!(b.data.timers[0].id, 2);
    assert_eq!(b.data.entries[0].id, 1);
    assert_eq!(a.data.entries[0].id, 1);
    b.data
        .entries
        .retain(|entry| entry.kind != Kind::Anniversary);
    b.data.entries[0].done = true;
    a.data.entries[1].title = "moved".into();
    a.merge(&mut doc);
    b.merge(&mut doc);
    a.merge(&mut doc);
    assert!(b.data.entries.iter().any(|e| e.title == "moved"));
    assert!(a.data.entries.iter().any(|e| e.title == "local" && e.done));
    assert!(!a.data.entries.iter().any(|e| e.kind == Kind::Anniversary));
    let old = doc.clone();
    b.merge(&mut doc);
    assert!(doc == old);
}
#[test]
fn matching_copies_and_interrupted_conflict_upload_do_not_duplicate() {
    let mut a = Device::new("A");
    let mut b = Device::new("B");
    let mut doc = Document::default();
    for pc in [&mut a, &mut b] {
        for _ in 0..2 {
            pc.data.put(item(Kind::Alarm, "wake")).unwrap();
        }
        pc.merge(&mut doc);
        assert_eq!(pc.data.entries.len(), 2);
    }
    let key = a.base.entries.keys().next().unwrap().clone();
    for (pc, title) in [(&mut a, "first"), (&mut b, "second")] {
        let id = pc.base.entries[&key].id;
        pc.data
            .entries
            .iter_mut()
            .find(|e| e.id == id)
            .unwrap()
            .title = title.into();
    }
    a.merge(&mut doc);
    (doc, _) = merge::plan(&b.config, &b.data, &b.base, &doc).unwrap();
    assert_eq!(b.merge(&mut doc), 1);
    a.merge(&mut doc);
    assert_eq!(a.data.entries.len(), 3);
    assert!(
        a.data
            .entries
            .iter()
            .any(|e| e.title == "second" && !e.enabled)
    );
    assert!(
        a.data
            .entries
            .iter()
            .any(|e| e.title == "first" && e.enabled)
    );
    a.data.entries.retain(|e| e.title != "first");
    b.data
        .entries
        .iter_mut()
        .find(|e| e.title == "first")
        .unwrap()
        .title = "recover".into();
    a.merge(&mut doc);
    assert_eq!(b.merge(&mut doc), 1);
    a.merge(&mut doc);
    assert!(a.data.entries.iter().any(|e| e.title == "recover"));
    doc = Document::default();
    a.merge(&mut doc);
    assert_eq!(a.data.entries.len(), 3);
}
#[test]
fn preferences_merge_by_field_and_respect_scopes_and_device_boundaries() {
    let mut a = Device::new("A");
    let mut b = Device::new("B");
    let mut doc = Document::default();
    a.config.start_with_windows = true;
    a.config.clock.font_size = 23;
    a.data.focus.work = 39;
    a.data.put(item(Kind::Birthday, "birthday")).unwrap();
    a.merge(&mut doc);
    let raw = serde_json::to_string(&doc).unwrap();
    for private in [
        "dav.example.org",
        "sync-user",
        "proxy",
        "start_with_windows",
        "selected_devices",
        "providers",
        "custom_file",
        "timers",
        "notices",
        "qweather_host",
    ] {
        assert!(!raw.contains(private));
    }
    b.config.cloud.preferences = false;
    b.merge(&mut doc);
    assert_ne!(b.config.clock.font_size, 23);
    assert_eq!(b.data.entries.len(), 1);
    b.config.cloud.preferences = true;
    b.config.cloud.entries = false;
    b.data.entries.clear();
    b.merge(&mut doc);
    assert_eq!(b.config.clock.font_size, 23);
    assert_eq!(b.data.focus.work, 39);
    assert!(!b.config.start_with_windows);
    a.config.clock.font_size = 24;
    b.config.clock.width = 300;
    a.config.weather.city = "海淀区".into();
    b.config.weather.latitude = 44.2;
    a.merge(&mut doc);
    assert_eq!(b.merge(&mut doc), 1);
    assert_eq!(b.config.weather.latitude, a.config.weather.latitude);
    assert_eq!(b.config.weather.city, "海淀区");
    a.merge(&mut doc);
    assert_eq!(a.config.clock.width, 300);
    assert_eq!(b.config.clock.font_size, 24);
    assert_eq!(a.data.entries.len(), 1);
    b.config.cloud.entries = true;
    b.merge(&mut doc);
    a.merge(&mut doc);
    assert!(a.data.entries.is_empty());
}
#[test]
fn bad_data_and_insecure_or_ambiguous_targets_are_rejected() {
    let mut s = settings();
    let target = s.credential().unwrap();
    s.address.pop();
    assert_eq!(s.credential().unwrap(), target);
    s.username = "other".into();
    assert_ne!(s.credential().unwrap(), target);
    for url in [
        "http://dav.example.org/",
        "https://a:b@dav.example.org/",
        "https://test/?access_token=x",
        "https://test/#a",
        "",
    ] {
        s.address = url.into();
        assert!(s.credential().is_err());
    }
    s.provider = Provider::GitHub;
    s.address = "owner/..".into();
    assert!(s.validate().is_err());
    s.address = "owner/demo".into();
    let github = s.credential().unwrap();
    s.provider = Provider::Gitee;
    assert_ne!(github, s.credential().unwrap());
    let mut doc = Document::default();
    Device::new("A").merge(&mut doc);
    for (key, value) in [
        ("version", json!(2)),
        ("format", json!("Other")),
        ("unknown", json!(true)),
        ("preferences", json!({})),
        ("entries", json!({"x":{}})),
    ] {
        let mut raw = serde_json::to_value(&doc).unwrap();
        raw[key] = value;
        assert!(Document::parse(&serde_json::to_vec(&raw).unwrap()).is_err());
    }
    assert!(Document::parse(br#"{"format":"LiteTray","version":1,"entries":{}}"#).is_err());
    assert!(Document::parse(&vec![0; MAX_BYTES + 1]).is_err());
}

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "litetray-sync-test-{}-{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn apply_checks_in_flight_changes_preserves_runtime_and_reopens_offline() {
    let temp = Temp::new();
    let dir = &temp.0;
    let path = dir.join("agenda.json");
    let mut store = Store::open(&path);
    let mut a = Device::new("A");
    a.config.clock.width = 290;
    a.data.put(item(Kind::Anniversary, "event")).unwrap();
    let mut doc = Document::default();
    a.merge(&mut doc);
    let mut b = Device::new("B");
    let plan =
        |config: &Config, store: &Store| merge::plan(config, &store.data, &b.base, &doc).unwrap().1;
    let stale = plan(&b.config, &store);
    store.change(|d| d.put(item(Kind::Todo, "during"))).unwrap();
    assert!(stale.apply(dir, &mut b.config, &mut store).is_err());
    let result = plan(&b.config, &store);
    let now = Utc::now();
    store.data.last_poll = now;
    assert!(result.apply(dir, &mut b.config, &mut store).unwrap());
    let saved = Store::open(&path);
    assert_eq!(saved.data.entries.len(), 2);
    assert_eq!(saved.data.last_poll, now);
    assert_eq!(
        config::load(&dir.join("config.json")).unwrap().clock.width,
        290
    );
    assert!(dir.join("before-cloud-sync.json").exists());
    assert_eq!(
        Baseline::load(&dir.join(format!("cloud-{}.json", b.config.cloud.target().unwrap())))
            .unwrap()
            .entries
            .len(),
        2
    );
}

struct Request {
    headers: String,
    body: Vec<u8>,
}
fn server(
    provider: Provider,
    steps: usize,
    mut respond: impl FnMut(usize, Request) -> (u16, String, String) + Send + 'static,
) -> (remote::Remote, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let root = format!("http://{}/demo/", listener.local_addr().unwrap());
    let handle = thread::spawn(move || {
        for step in 0..steps {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(4)))
                .unwrap();
            let mut reader = BufReader::new(&stream);
            let mut headers = String::new();
            let mut size = 0;
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
                if let Some(length) = line.to_ascii_lowercase().strip_prefix("content-length: ") {
                    size = length.trim().parse().unwrap();
                }
                headers.push_str(&line.to_ascii_lowercase());
            }
            let mut body = vec![0; size];
            reader.read_exact(&mut body).unwrap();
            let (status, extra, data) = respond(step, Request { headers, body });
            write!(stream,"HTTP/1.1 {status} Reply\r\nConnection: close\r\nContent-Length: {}\r\n{extra}\r\n{data}",data.len()).unwrap();
        }
    });
    let agent = ureq::Agent::config_builder()
        .proxy(None)
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(4)))
        .build()
        .into();
    (
        remote::Remote {
            provider,
            root,
            secret: "test-token".into(),
            agent,
        },
        handle,
    )
}
#[test]
fn webdav_first_sync_then_retry_after_another_device_writes() {
    let temp = Temp::new();
    let mut a = Device::new("a");
    let mut b = Device::new("b");
    a.data.put(item(Kind::Todo, "one")).unwrap();
    b.data.put(item(Kind::Event, "two")).unwrap();
    let mut doc = Document::default();
    b.merge(&mut doc);
    let other = serde_json::to_string(&doc).unwrap();
    let (remote, handle) = server(Provider::WebDav, 5, move |step, request| {
        let h = request.headers;
        assert!(h.contains("authorization: test-token"));
        match step {
            0 => {
                assert!(h.starts_with("get /demo/litetray-data.json "));
                (404, String::new(), String::new())
            }
            1 => {
                assert!(h.starts_with("propfind /demo/ ") && h.contains("depth: 0"));
                (207, String::new(), String::new())
            }
            2 => {
                assert!(h.starts_with("put ") && h.contains("if-none-match: *"));
                (412, String::new(), String::new())
            }
            3 => (200, "ETag: \"two\"\r\n".into(), other.clone()),
            _ => {
                assert!(h.starts_with("put ") && h.contains("if-match: \"two\""));
                assert_eq!(
                    Document::parse(&request.body)
                        .unwrap()
                        .entries
                        .unwrap()
                        .len(),
                    2
                );
                (204, String::new(), String::new())
            }
        }
    });
    let result = synchronize(&temp.0, a.config, a.data, &remote).unwrap();
    handle.join().unwrap();
    assert!(result.uploaded);
    assert_eq!(result.data.entries.len(), 2);
}
#[test]
fn private_repos_use_content_sha_and_provider_specific_authentication() {
    for provider in [Provider::GitHub, Provider::Gitee] {
        let mut doc = Document::default();
        Device::new("a").merge(&mut doc);
        let bytes = serde_json::to_vec(&doc).unwrap();
        let encoded = STANDARD.encode(&bytes);
        let (remote, handle) = server(provider, 4, move |step, request| {
            let github = provider == Provider::GitHub;
            let h = request.headers;
            assert_eq!(h.contains("authorization: test-token"), github);
            assert_eq!(h.contains("access_token=test-token"), !github && step < 2);
            match step {
                0 => (
                    200,
                    String::new(),
                    json!({"private":true,"permissions":{"push":true}}).to_string(),
                ),
                1 => (
                    200,
                    String::new(),
                    json!({"sha":"abcde","content":format!("{encoded}\n")}).to_string(),
                ),
                _ => {
                    assert!(h.starts_with(if step == 2 || github { "put " } else { "post " }));
                    let body: Value = serde_json::from_slice(&request.body).unwrap();
                    assert_eq!(body["content"], encoded);
                    assert_eq!(body["sha"].as_str(), (step == 2).then_some("abcde"));
                    assert_eq!(
                        body["access_token"].as_str(),
                        (!github).then_some("test-token")
                    );
                    (201, String::new(), "{}".into())
                }
            }
        });
        let (incoming, sha) = remote.read().unwrap();
        assert!(incoming == doc);
        assert!(remote.write(sha.as_deref(), bytes.clone()).unwrap());
        assert!(remote.write(None, bytes).unwrap());
        handle.join().unwrap();
    }
}
#[test]
fn public_repos_weak_etags_and_redirects_are_rejected_without_echoing_secrets() {
    for (provider, status, header, body) in [
        (Provider::GitHub, 200, "", r#"{"private":false}"#),
        (
            Provider::Gitee,
            200,
            "",
            r#"{"private":true,"permissions":{"push":false}}"#,
        ),
        (Provider::WebDav, 200, "ETag: W/\"x\"\r\n", "test-token"),
        (
            Provider::WebDav,
            302,
            "Location: https://example.org/\r\n",
            "test-token",
        ),
        (Provider::WebDav, 401, "", "test-token"),
    ] {
        let (remote, handle) = server(provider, 1, move |_, _| {
            (status, header.into(), body.into())
        });
        let error = remote.read().err().unwrap();
        handle.join().unwrap();
        assert!(!error.contains("test-token"));
    }
}
#[test]
fn interrupted_first_upload_reserves_identical_keys_and_preserves_coordinates() {
    let mut a = Device::new("A");
    a.config.weather.latitude = 30.12345678901234;
    a.data.put(item(Kind::Todo, "copy")).unwrap();
    let (mut remote, _) = merge::plan(&a.config, &a.data, &a.base, &Document::default()).unwrap();
    a.data.put(item(Kind::Todo, "copy")).unwrap();
    a.data.entries.reverse();
    a.merge(&mut remote);
    assert_eq!(a.data.entries.len(), 2);
    assert_eq!(a.base.entries.len(), 2);
    assert_eq!(a.config.weather.latitude, 30.12345678901234);
    let (next, result) = merge::plan(&a.config, &a.data, &a.base, &remote).unwrap();
    assert!(!result.baseline_changed);
    assert!(next == remote);
}

#[test]
fn failed_baseline_commit_restores_local_data_for_retry() {
    let temp = Temp::new();
    let dir = &temp.0;
    let path = dir.join("agenda.json");
    let mut store = Store::open(&path);
    let mut a = Device::new("A");
    a.config.clock.width = 290;
    a.data.put(item(Kind::Anniversary, "event")).unwrap();
    let mut doc = Document::default();
    a.merge(&mut doc);
    let mut b = Device::new("B");
    let original = b.config.clock.width;
    let (_, result) = merge::plan(&b.config, &store.data, &b.base, &doc).unwrap();
    fs::create_dir(dir.join(format!("cloud-{}.json", b.config.cloud.target().unwrap()))).unwrap();
    assert!(result.apply(dir, &mut b.config, &mut store).is_err());
    assert_eq!(b.config.clock.width, original);
    assert_eq!(
        config::load(&dir.join("config.json")).unwrap().clock.width,
        original
    );
    assert!(store.data.entries.is_empty());
    assert!(Store::open(&path).data.entries.is_empty());
}
