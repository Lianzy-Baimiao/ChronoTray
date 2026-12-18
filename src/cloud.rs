//! A private, user-owned file. Only the selected portable fields cross devices.
mod merge;
mod remote;
#[cfg(test)]
mod tests;

use crate::{
    config::{self, Config},
    organizer::{Entry, Organizer, Store},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::Path};

const FILE: &str = "litetray-data.json";
const MAX_BYTES: usize = 10 * 1024 * 1024;
const INVALID: &str = "同步文件格式或版本不受支持，已保留原文件";
const TOO_LARGE: &str = "同步数据过大，请减少事项或备注";
const LOCAL_ERROR: &str = "无法读写本机同步记录，请检查数据目录";

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    #[default]
    WebDav,
    GitHub,
    Gitee,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub provider: Provider,
    pub address: String,
    pub username: String,
    pub preferences: bool,
    pub entries: bool,
    pub automatic: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            provider: Provider::WebDav,
            address: String::new(),
            username: String::new(),
            preferences: true,
            entries: true,
            automatic: false,
        }
    }
}

impl Settings {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn validate(&self) -> Result<(), String> {
        if !self.entries && !self.preferences {
            return Err("请至少选择一项同步内容".into());
        }
        if self.address.is_empty() && !self.automatic && self.username.is_empty() {
            return Ok(());
        }
        self.endpoint().map(drop)
    }

    fn endpoint(&self) -> Result<String, String> {
        if self.address.len() > 2048 || self.address.contains(char::is_control) {
            return Err("同步地址无效".into());
        }
        if self.provider == Provider::WebDav {
            let error = "请填写 HTTPS 目录地址，账号和密码单独填写";
            let mut url = url::Url::parse(&self.address).map_err(|_| error)?;
            if url.scheme() != "https"
                || url.host_str().is_none()
                || !url.username().is_empty()
                || url.password().is_some()
                || url.query().is_some()
                || url.fragment().is_some()
            {
                return Err(error.into());
            }
            if self.username.trim().is_empty()
                || self.username.len() > 512
                || self.username.contains(':')
                || self.username.contains(char::is_control)
            {
                return Err("请填写有效的 WebDAV 用户名".into());
            }
            url.path_segments_mut()
                .map_err(|_| error)?
                .pop_if_empty()
                .push("");
            Ok(url.into())
        } else {
            config::validate_repository(&self.address)
                .map_err(|_| "私有仓库请填写 owner/repository")?;
            let root = if self.provider == Provider::GitHub {
                "https://api.github.com/repos"
            } else {
                "https://gitee.com/api/v5/repos"
            };
            Ok(format!("{root}/{}", self.address))
        }
    }
    fn target(&self) -> Result<String, String> {
        Ok(hash(format!("{}\n{}", self.endpoint()?, self.username)))
    }
    pub fn credential(&self) -> Result<String, String> {
        Ok(format!("LiteTray/Cloud/{}", self.target()?))
    }
}
fn hash(data: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(data))
}

type Entries = BTreeMap<String, Entry>;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    format: String,
    version: u32,
    preferences: Option<Value>,
    entries: Option<Entries>,
}
impl Default for Document {
    fn default() -> Self {
        Self {
            format: "LiteTray".into(),
            version: 1,
            preferences: None,
            entries: None,
        }
    }
}
impl Document {
    fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_BYTES {
            return Err(TOO_LARGE.into());
        }
        let raw: Value = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
        let doc: Self = serde_json::from_value(raw.clone()).map_err(|_| INVALID)?;
        if doc.format != "LiteTray"
            || doc.version != 1
            || (doc.preferences.is_none() && doc.entries.is_none())
            || serde_json::to_value(&doc).map_err(|_| INVALID)? != raw
        {
            return Err(INVALID.into());
        }
        if let Some(settings) = &doc.preferences {
            merge::apply_preferences(&mut Config::default(), &mut Organizer::default(), settings)?;
        }
        if let Some(entries) = &doc.entries {
            if entries.len() > 5000 {
                return Err(TOO_LARGE.into());
            }
            for (key, entry) in entries {
                if !valid_key(key)
                    || entry.id != 0
                    || entry.validate().is_err()
                    || entry.title.contains('\0')
                    || entry.notes.contains('\0')
                {
                    return Err(INVALID.into());
                }
            }
        }
        Ok(doc)
    }
}
fn valid_key(key: &str) -> bool {
    key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit())
}

// Each cloud key maps to the last common entry with this PC's numeric id.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Baseline {
    device: String,
    preferences: Option<Value>,
    entries: Entries,
}
impl Baseline {
    fn load(path: &Path) -> Result<Self, String> {
        match fs::metadata(path) {
            Ok(meta) if meta.len() <= MAX_BYTES as u64 => {
                let bytes = fs::read(path).map_err(|_| LOCAL_ERROR)?;
                let base: Self = serde_json::from_slice(&bytes).map_err(|_| LOCAL_ERROR)?;
                let mut ids = std::collections::BTreeSet::new();
                if !valid_key(&base.device)
                    || base.entries.iter().any(|(key, entry)| {
                        !valid_key(key)
                            || entry.id == 0
                            || !ids.insert(entry.id)
                            || entry.validate().is_err()
                    })
                {
                    return Err(LOCAL_ERROR.into());
                }
                if let Some(prefs) = &base.preferences {
                    merge::apply_preferences(
                        &mut Config::default(),
                        &mut Organizer::default(),
                        prefs,
                    )
                    .map_err(|_| LOCAL_ERROR)?;
                }
                Ok(base)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let mut id = [0; 16];
                getrandom::fill(&mut id).map_err(|_| LOCAL_ERROR)?;
                let base = Self {
                    device: hash(id),
                    preferences: None,
                    entries: Entries::new(),
                };
                // Persist the device id before the first PUT, including on interrupted uploads.
                write_json(path, &base)?;
                Ok(base)
            }
            _ => Err(LOCAL_ERROR.into()),
        }
    }
}
fn write_json(path: &Path, value: &impl Serialize) -> Result<(), String> {
    let bytes = serde_json::to_vec(value).map_err(|_| LOCAL_ERROR)?;
    if bytes.len() > MAX_BYTES {
        return Err(TOO_LARGE.into());
    }
    config::atomic_write(path, &bytes).map_err(|_| LOCAL_ERROR.into())
}

pub struct Outcome {
    before: Config,
    original: Organizer,
    after: Config,
    data: Organizer,
    base: Baseline,
    baseline_changed: bool,
    pub conflicts: usize,
    pub uploaded: bool,
}
impl Outcome {
    pub fn incoming(&self) -> &Organizer {
        &self.data
    }

    /// Apply only to the snapshot used to merge. A timer may have ticked while
    /// waiting for the network, so copy only fields owned by synchronization.
    pub fn apply(self, dir: &Path, saved: &mut Config, store: &mut Store) -> Result<bool, String> {
        let config_changed =
            serde_json::to_value(&self.before).ok() != serde_json::to_value(&self.after).ok();
        let state = dir.join(format!("cloud-{}.json", self.before.cloud.target()?));
        if store.error.is_some()
            || serde_json::to_value(&self.before).ok() != serde_json::to_value(&*saved).ok()
            || self.original.entries != store.data.entries
            || self.original.focus != store.data.focus
            || self.original.next_id != store.data.next_id
        {
            return Err("本机数据已变化，请重新同步".into());
        }
        let organizer_changed =
            self.data.entries != store.data.entries || self.data.focus != store.data.focus;
        let config_path = dir.join("config.json");
        if config_changed || organizer_changed {
            let backup = serde_json::json!({"preferences": merge::preferences(saved,&store.data), "entries": store.data.entries});
            write_json(&dir.join("before-cloud-sync.json"), &backup)?;
        }
        if config_changed {
            config::save(&config_path, &self.after)?;
        }
        if organizer_changed
            && let Err(error) = store.change(|current| {
                current.entries = self.data.entries;
                current.next_id = self.data.next_id;
                current.focus = self.data.focus;
                Ok(())
            })
        {
            if config_changed {
                config::save(&config_path, saved)?;
            }
            return Err(error);
        }
        if self.baseline_changed
            && let Err(error) = write_json(&state, &self.base)
        {
            // A retry must see the same local ids and common ancestor.
            if config_changed {
                config::save(&config_path, saved)?;
            }
            if organizer_changed {
                store.change(|current| {
                    current.entries = self.original.entries;
                    current.next_id = self.original.next_id;
                    current.focus = self.original.focus;
                    Ok(())
                })?;
            }
            return Err(error);
        }
        *saved = self.after;
        Ok(config_changed)
    }
}

pub fn test(config: &Config, secret: &str) -> Result<bool, String> {
    let remote = remote::Remote::connect(config, secret)?;
    Ok(remote.read()?.1.is_some())
}

pub fn sync(dir: &Path, config: Config, data: Organizer, secret: &str) -> Result<Outcome, String> {
    let remote = remote::Remote::connect(&config, secret)?;
    synchronize(dir, config, data, &remote)
}
fn synchronize(
    dir: &Path,
    config: Config,
    data: Organizer,
    remote: &remote::Remote,
) -> Result<Outcome, String> {
    config.validate()?;
    data.validate()?;
    let base = Baseline::load(&dir.join(format!("cloud-{}.json", config.cloud.target()?)))?;
    for _ in 0..3 {
        let (doc, revision) = remote.read()?;
        let (merged, mut result) = merge::plan(&config, &data, &base, &doc)?;
        if merged != doc {
            let bytes = serde_json::to_vec(&merged).map_err(|_| INVALID)?;
            Document::parse(&bytes)?;
            if !remote.write(revision.as_deref(), bytes)? {
                continue;
            }
            result.uploaded = true;
        }
        return Ok(result);
    }
    Err("其他设备正在写入，请稍后重试".into())
}
