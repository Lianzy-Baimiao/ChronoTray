use super::*;
use config::{ProxyConfig, ProxyMode, ProxyProtocol};
use http::JsonHttp;

pub(super) const PAGE: usize = 4;
pub(super) const MODE: u16 = 660;
pub(super) const PROTOCOL: u16 = 661;
pub(super) const HOST: u16 = 662;
pub(super) const PORT: u16 = 663;
pub(super) const TEST: u16 = 664;
const TEST_RESULT: u16 = 666;
pub(super) const TOOLS: u16 = 670;

#[derive(Default)]
pub(super) struct State {
    serial: u64,
    pub active: Option<(u64, ProxyConfig)>,
    invalidated: bool,
    message: String,
}

impl App {
    pub(super) unsafe fn proxy_settings(&mut self, c: &Config, x: i32, total: i32, y: i32) {
        unsafe {
            self.section("网络代理", x, y + 5, total - 396);
            self.combo(
                &["跟随系统代理", "直接连接", "手动代理"],
                match c.proxy.mode {
                    ProxyMode::System => 0,
                    ProxyMode::Direct => 1,
                    ProxyMode::Manual => 2,
                },
                MODE,
                x + total - 374,
                y,
                212,
            );
            for (id, label, x, w) in [
                (667, "代理协议", x, 150),
                (668, "服务器地址", x + 166, total - 322),
                (669, "代理端口", x + total - 140, 140),
            ] {
                self.control("STATIC", label, id, SS_LEFT as u32, x, y + 50, w, 22);
            }
            self.combo(
                &["HTTP", "HTTPS", "SOCKS5"],
                match c.proxy.protocol {
                    ProxyProtocol::Http => 0,
                    ProxyProtocol::Https => 1,
                    ProxyProtocol::Socks5 => 2,
                },
                PROTOCOL,
                x,
                y + 76,
                150,
            );
            self.control(
                "EDIT",
                &c.proxy.host,
                HOST,
                WS_TABSTOP | ES_AUTOHSCROLL as u32,
                x + 166,
                y + 76,
                total - 322,
                30,
            );
            self.control(
                "EDIT",
                &c.proxy.port.to_string(),
                PORT,
                WS_TABSTOP | ES_AUTOHSCROLL as u32,
                x + total - 140,
                y + 76,
                140,
                30,
            );
            self.button("测试连接", TEST, x + total - 150, y, 150);
            self.control(
                "STATIC",
                "",
                TEST_RESULT,
                SS_LEFT as u32,
                x,
                y + 118,
                total,
                48,
            );
        }
    }

    pub(super) fn collect_proxy(&self) -> Result<ProxyConfig, String> {
        let mode = match self.selected(MODE) {
            1 => ProxyMode::Direct,
            2 => ProxyMode::Manual,
            _ => ProxyMode::System,
        };
        let port = match self.text(PORT).trim().parse::<u16>() {
            Ok(port) => port,
            Err(_) if mode != ProxyMode::Manual => self.draft.proxy.port,
            Err(_) => return Err(tr("代理端口应为 1–65535 的整数").into()),
        };
        Ok(ProxyConfig {
            mode,
            protocol: match self.selected(PROTOCOL) {
                1 => ProxyProtocol::Https,
                2 => ProxyProtocol::Socks5,
                _ => ProxyProtocol::Http,
            },
            host: self.text(HOST).trim().into(),
            port,
        })
    }

    pub(super) unsafe fn sync_proxy_controls(&self) {
        unsafe {
            if self.page != PAGE || self.page_host.is_null() {
                return;
            }
            let mode = self.selected(MODE);
            for id in [PROTOCOL, HOST, PORT, 667, 668, 669] {
                let control = self.field(id);
                if (GetWindowLongW(control, GWL_STYLE) as u32 & WS_VISIBLE != 0) != (mode == 2) {
                    ShowWindow(control, if mode == 2 { SW_SHOWNA } else { SW_HIDE });
                    InvalidateRect(self.page_host, null(), 0);
                }
                EnableWindow(self.field(id), i32::from(mode == 2));
            }
            EnableWindow(
                self.field(TEST),
                i32::from(self.proxy_test.active.is_none()),
            );
            set_text(
                self.field(TEST),
                if self.proxy_test.active.is_some() {
                    "正在测试…"
                } else {
                    "测试连接"
                },
            );
            let result = self.field(TEST_RESULT);
            let message = &self.proxy_test.message;
            set_text(result, message);
            if !message.is_empty() {
                let anchor = widgets::field_box(
                    self.field(if mode == 2 { HOST } else { TEST }),
                    self.page_host,
                );
                let rect = widgets::field_box(result, self.page_host);
                SetWindowPos(
                    result,
                    null_mut(),
                    rect.left,
                    anchor.bottom + self.scale(10),
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE,
                );
            }
            ShowWindow(
                result,
                if message.is_empty() {
                    SW_HIDE
                } else {
                    SW_SHOWNA
                },
            );
            let last = if !message.is_empty() {
                TEST_RESULT
            } else if mode == 2 {
                HOST
            } else {
                TEST
            };
            self.flow_after(TOOLS, last, 26);
            page::finish(self.page_host);
        }
    }

    pub(super) unsafe fn proxy_input_changed(&mut self) {
        unsafe {
            self.proxy_test.invalidated |= self.proxy_test.active.is_some();
            self.proxy_test.message = if self.proxy_test.active.is_some() {
                tr("代理设置已修改；当前测试结果将被忽略，请完成后重新测试。").into()
            } else {
                String::new()
            };
            self.sync_proxy_controls();
        }
    }

    pub(super) unsafe fn start_proxy_test(&mut self) {
        unsafe {
            if self.proxy_test.active.is_some() {
                return;
            }
            let proxy = match self.collect_proxy().and_then(|proxy| {
                proxy.validate().map_err(|error| tr(&error).to_string())?;
                Ok(proxy)
            }) {
                Ok(proxy) => proxy,
                Err(error) => {
                    self.proxy_test.message = error;
                    self.sync_proxy_controls();
                    return;
                }
            };
            let client = match http::Client::with_proxy(8, &proxy) {
                Ok(client) => client,
                Err(error) => {
                    self.proxy_test.message = tr(&error).into();
                    self.sync_proxy_controls();
                    return;
                }
            };
            self.proxy_test.serial = self.proxy_test.serial.wrapping_add(1);
            let serial = self.proxy_test.serial;
            self.proxy_test.active = Some((serial, proxy.clone()));
            self.proxy_test.invalidated = false;
            self.proxy_test.message = tr("正在检查 Open-Meteo 连接…").into();
            self.sync_proxy_controls();
            let weather = self.saved.weather.clone();
            let sender = self.tx.clone();
            let window = self.hwnd as usize;
            thread::spawn(move || {
                let started = Instant::now();
                let result = probe(&client, &weather).map(|()| started.elapsed());
                let _ = sender.send(Event::ProxyTest(serial, proxy, result));
                PostMessageW(window as HWND, WM_RESULT, 0, 0);
            });
        }
    }

    pub(super) unsafe fn receive_proxy_test(
        &mut self,
        serial: u64,
        proxy: ProxyConfig,
        result: Result<Duration, String>,
    ) {
        unsafe {
            if self
                .proxy_test
                .active
                .as_ref()
                .is_none_or(|(active, _)| *active != serial)
            {
                return;
            }
            self.proxy_test.active = None;
            let current = if self.page == PAGE && !self.page_host.is_null() {
                self.collect_proxy().ok()
            } else {
                Some(self.draft.proxy.clone())
            };
            self.proxy_test.message = if self.proxy_test.invalidated
                || current.as_ref() != Some(&proxy)
            {
                tr("代理设置已修改，请重新测试。").into()
            } else {
                match result {
                    Ok(elapsed) if i18n::english() => format!(
                        "Connection succeeded · Open-Meteo · {:.2} s",
                        elapsed.as_secs_f64()
                    ),
                    Ok(elapsed) => {
                        format!("连接成功 · Open-Meteo · {:.2} 秒", elapsed.as_secs_f64())
                    }
                    Err(error) if i18n::english() => format!("Connection failed: {}", tr(&error)),
                    Err(error) => format!("连接失败：{error}"),
                }
            };
            self.sync_proxy_controls();
        }
    }
}

fn probe(client: &dyn JsonHttp, weather: &config::WeatherConfig) -> Result<(), String> {
    let mut url = url::Url::parse("https://api.open-meteo.com/v1/forecast").unwrap();
    url.query_pairs_mut()
        .append_pair("latitude", &weather.latitude.to_string())
        .append_pair("longitude", &weather.longitude.to_string())
        .append_pair("current", "temperature_2m")
        .append_pair("forecast_days", "1");
    let response = client.get(url.as_str(), &[])?;
    if response.status != 200 {
        return Err(format!("Open-Meteo HTTP {}", response.status));
    }
    if response.value["current"]["temperature_2m"]
        .as_f64()
        .is_none_or(|value| !value.is_finite())
    {
        return Err("天气服务返回的数据无效".into());
    }
    Ok(())
}
