use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use ureq::http::{Request, Response};

pub(super) struct Remote {
    pub(super) provider: Provider,
    pub(super) root: String,
    pub(super) secret: String,
    pub(super) agent: ureq::Agent,
}

const NETWORK: &str = "云端连接失败，请检查网络、代理和地址";
const AUTH: &str = "请检查账号、应用密码或令牌的读写权限";
const WEAK: &str = "该 WebDAV 目录未提供强 ETag，无法安全同步";
fn failure(status: u16) -> String {
    match status {
        401 | 403 => AUTH.into(),
        404 => "请检查目录、私有仓库地址和访问权限".into(),
        413 => TOO_LARGE.into(),
        429 => "请求过于频繁，请稍后重试".into(),
        _ => format!("{} (HTTP {status})", crate::i18n::tr("云端请求失败")),
    }
}
fn body(mut response: Response<ureq::Body>) -> Result<Vec<u8>, String> {
    response
        .body_mut()
        .with_config()
        .limit((MAX_BYTES * 2) as u64)
        .read_to_vec()
        .map_err(|_| "同步文件过大或下载中断".into())
}
fn metadata(response: Response<ureq::Body>) -> Result<Value, String> {
    if response.status().as_u16() != 200 {
        return Err(failure(response.status().as_u16()));
    }
    serde_json::from_slice(&body(response)?).map_err(|_| INVALID.into())
}
impl Remote {
    pub(super) fn connect(config: &Config, secret: &str) -> Result<Self, String> {
        let settings = &config.cloud;
        settings.validate()?;
        if secret.trim().is_empty() || secret.len() > 2400 || secret.contains(char::is_control) {
            return Err(AUTH.into());
        }
        let root = settings.endpoint()?;
        let secret = match settings.provider {
            Provider::WebDav => format!(
                "Basic {}",
                STANDARD.encode(format!("{}:{secret}", settings.username))
            ),
            Provider::GitHub => format!("Bearer {secret}"),
            Provider::Gitee => secret.to_owned(),
        };
        Ok(Self {
            provider: settings.provider,
            root,
            secret,
            agent: crate::http::Client::with_proxy(20, &config.proxy)?.agent,
        })
    }
    fn file(&self) -> String {
        match self.provider {
            Provider::WebDav => format!("{}{FILE}", self.root),
            _ => format!("{}/contents/{FILE}", self.root),
        }
    }
    fn request(
        &self,
        method: &str,
        url: &str,
        headers: &[(&str, &str)],
        content: Vec<u8>,
    ) -> Result<Response<ureq::Body>, String> {
        let mut target = url::Url::parse(url).map_err(|_| NETWORK)?;
        let mut request = Request::builder().method(method);
        if self.provider == Provider::Gitee {
            if method == "GET" {
                target
                    .query_pairs_mut()
                    .append_pair("access_token", &self.secret);
            }
        } else {
            request = request.header("Authorization", &self.secret);
        }
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let request = request
            .uri(target.as_str())
            .body(content)
            .map_err(|_| NETWORK)?;
        // Never forward credentials to redirects or include request URLs in errors.
        let request = self
            .agent
            .configure_request(request)
            .allow_non_standard_methods(method == "PROPFIND")
            .build();
        self.agent.run(request).map_err(|_| NETWORK.into())
    }
    pub(super) fn read(&self) -> Result<(Document, Option<String>), String> {
        if self.provider != Provider::WebDav {
            let repo = metadata(self.request("GET", &self.root, &[], vec![])?)?;
            if repo["private"] != true {
                return Err("同步只支持私有仓库".into());
            }
            if repo["permissions"]["push"] == false || repo["permission"]["push"] == false {
                return Err(AUTH.into());
            }
        }
        let response = self.request("GET", &self.file(), &[], vec![])?;
        match response.status().as_u16() {
            200 => (),
            404 => {
                if self.provider == Provider::WebDav {
                    let dir = self.request("PROPFIND", &self.root, &[("Depth", "0")], vec![])?;
                    if dir.status().as_u16() != 207 {
                        return Err(failure(dir.status().as_u16()));
                    }
                }
                return Ok((Document::default(), None));
            }
            status => return Err(failure(status)),
        }
        if self.provider == Provider::WebDav {
            let etag = response
                .headers()
                .get("ETag")
                .and_then(|tag| tag.to_str().ok())
                .filter(|tag| {
                    tag.len() >= 2
                        && tag.starts_with('"')
                        && tag.ends_with('"')
                        && !tag[1..tag.len() - 1].contains('"')
                })
                .ok_or(WEAK)?
                .to_owned();
            return Ok((Document::parse(&body(response)?)?, Some(etag)));
        }
        let info = metadata(response)?;
        let sha = info["sha"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 128 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or(INVALID)?;
        if info["size"].as_u64().is_some_and(|n| n > MAX_BYTES as u64) {
            return Err(TOO_LARGE.into());
        }
        let bytes = match info["content"].as_str().filter(|c| !c.is_empty()) {
            Some(content) => STANDARD
                .decode(content.replace(['\r', '\n'], ""))
                .map_err(|_| INVALID)?,
            None => {
                let url = if self.provider == Provider::Gitee {
                    format!("{}/raw/{FILE}", self.root)
                } else {
                    self.file()
                };
                let raw = self.request(
                    "GET",
                    &url,
                    &[("Accept", "application/vnd.github.raw+json")],
                    vec![],
                )?;
                if raw.status().as_u16() != 200 {
                    return Err(failure(raw.status().as_u16()));
                }
                body(raw)?
            }
        };
        Ok((Document::parse(&bytes)?, Some(sha.to_owned())))
    }
    /// A false result means the caller must fetch and merge again.
    pub(super) fn write(&self, revision: Option<&str>, bytes: Vec<u8>) -> Result<bool, String> {
        let mut headers = vec![("Content-Type", "application/json")];
        let mut method = "PUT";
        let content = if self.provider == Provider::WebDav {
            headers.push(match revision {
                Some(etag) => ("If-Match", etag),
                None => ("If-None-Match", "*"),
            });
            bytes
        } else {
            let mut data =
                serde_json::json!({"message":"Sync ChronoTray", "content": STANDARD.encode(bytes)});
            if let Some(sha) = revision {
                data["sha"] = sha.into();
            }
            if self.provider == Provider::Gitee {
                data["access_token"] = self.secret.clone().into();
                if revision.is_none() {
                    method = "POST";
                }
            }
            serde_json::to_vec(&data).map_err(|_| INVALID)?
        };
        let response = self.request(method, &self.file(), &headers, content)?;
        match response.status().as_u16() {
            200 | 201 | 204 => Ok(true),
            409 | 412 => Ok(false),
            422 if self.provider != Provider::WebDav => Ok(false),
            status => Err(failure(status)),
        }
    }
}
