//! SNTPv4 time synchronization client, mainland China presets and state storage.
use chrono::{DateTime, Datelike, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    net::{IpAddr, Ipv6Addr, SocketAddr, ToSocketAddrs, UdpSocket},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const NTP_UNIX_OFFSET: i64 = 2_208_988_800;
const NTP_ERA_SECONDS: i64 = 1i64 << 32;
const NTP_DEFAULT_PORT: u16 = 123;
const NTP_PACKET_LEN: usize = 48;
const DEFAULT_TIMEOUT: Duration = Duration::from_millis(2500);
const MAX_IPS_PER_HOST: usize = 2;
const MIN_VALID_YEAR: i32 = 2020;
const MAX_VALID_YEAR: i32 = 2100;

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TimeSyncSource {
    #[default]
    AutoChina,
    Tencent,
    Aliyun,
    Ntsc,
    AppleAsia,
    Windows,
    CnPool,
    Custom,
}

impl TimeSyncSource {
    pub const ALL: [Self; 8] = [
        Self::AutoChina,
        Self::Tencent,
        Self::Aliyun,
        Self::Ntsc,
        Self::AppleAsia,
        Self::Windows,
        Self::CnPool,
        Self::Custom,
    ];

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|&item| item == self).unwrap_or(0)
    }

    pub fn from_index(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or_default()
    }

    pub fn as_cli_value(self) -> &'static str {
        match self {
            Self::AutoChina => "auto_china",
            Self::Tencent => "tencent",
            Self::Aliyun => "aliyun",
            Self::Ntsc => "ntsc",
            Self::AppleAsia => "apple_asia",
            Self::Windows => "windows",
            Self::CnPool => "cn_pool",
            Self::Custom => "custom",
        }
    }

    pub fn from_cli_value(value: &str) -> Option<Self> {
        match value {
            "auto_china" => Some(Self::AutoChina),
            "tencent" => Some(Self::Tencent),
            "aliyun" => Some(Self::Aliyun),
            "ntsc" => Some(Self::Ntsc),
            "apple_asia" => Some(Self::AppleAsia),
            "windows" => Some(Self::Windows),
            "cn_pool" => Some(Self::CnPool),
            "custom" => Some(Self::Custom),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::AutoChina => "自动优选（国内）",
            Self::Tencent => "腾讯云 (ntp.tencent.com)",
            Self::Aliyun => "阿里云 (ntp.aliyun.com)",
            Self::Ntsc => "国家授时中心 (ntp.ntsc.ac.cn)",
            Self::AppleAsia => "苹果亚洲 (time.asia.apple.com)",
            Self::Windows => "微软 (time.windows.com)",
            Self::CnPool => "NTP Pool 中国 (cn.pool.ntp.org)",
            Self::Custom => "自定义服务器",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::AutoChina => "优先访问腾讯云与阿里云国内 BGP 节点，不可达时自动切换苹果亚洲与微软。",
            Self::Tencent => "腾讯云国内 BGP 节点（主 ntp.tencent.com，备 ntp2.tencent.com），三网延迟低。",
            Self::Aliyun => "阿里云国内 BGP 节点（主 ntp.aliyun.com，备 ntp1.aliyun.com），稳定覆盖全国。",
            Self::Ntsc => "中国科学院国家授时中心官方时间源（ntp.ntsc.ac.cn），跨网延迟可能略有波动。",
            Self::AppleAsia => "苹果亚洲授时节点（time.asia.apple.com），Stratum 1 高精度时间源。",
            Self::Windows => "Windows 官方默认授时节点（time.windows.com）。",
            Self::CnPool => "NTP Pool 中国区公共节点池（cn.pool.ntp.org），按 DNS 轮询分配。",
            Self::Custom => "填写自定义 NTP 服务器主机名或 IP，支持 host:port（默认 UDP 123）。",
        }
    }

    pub fn preset_hosts(self) -> &'static [&'static str] {
        match self {
            Self::AutoChina => &[
                "ntp.tencent.com",
                "ntp.aliyun.com",
                "time.asia.apple.com",
                "time.windows.com",
            ],
            Self::Tencent => &["ntp.tencent.com", "ntp2.tencent.com"],
            Self::Aliyun => &["ntp.aliyun.com", "ntp1.aliyun.com"],
            Self::Ntsc => &["ntp.ntsc.ac.cn"],
            Self::AppleAsia => &["time.asia.apple.com"],
            Self::Windows => &["time.windows.com"],
            Self::CnPool => &["cn.pool.ntp.org"],
            Self::Custom => &[],
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TimeSyncInterval {
    Every30Minutes,
    Hourly,
    #[default]
    Every6Hours,
    Every12Hours,
    Daily,
    Weekly,
}

impl TimeSyncInterval {
    pub const ALL: [Self; 6] = [
        Self::Every30Minutes,
        Self::Hourly,
        Self::Every6Hours,
        Self::Every12Hours,
        Self::Daily,
        Self::Weekly,
    ];

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|&item| item == self).unwrap_or(2)
    }

    pub fn from_index(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or_default()
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Every30Minutes => "每 30 分钟",
            Self::Hourly => "每 1 小时",
            Self::Every6Hours => "每 6 小时",
            Self::Every12Hours => "每 12 小时",
            Self::Daily => "每天",
            Self::Weekly => "每周",
        }
    }

    pub fn as_cli_value(self) -> &'static str {
        match self {
            Self::Every30Minutes => "30m",
            Self::Hourly => "1h",
            Self::Every6Hours => "6h",
            Self::Every12Hours => "12h",
            Self::Daily => "1d",
            Self::Weekly => "7d",
        }
    }

    pub fn from_cli_value(value: &str) -> Option<Self> {
        match value {
            "30m" | "every30_minutes" => Some(Self::Every30Minutes),
            "1h" | "hourly" => Some(Self::Hourly),
            "6h" | "every6_hours" => Some(Self::Every6Hours),
            "12h" | "every12_hours" => Some(Self::Every12Hours),
            "1d" | "daily" => Some(Self::Daily),
            "7d" | "weekly" => Some(Self::Weekly),
            _ => None,
        }
    }

    /// ISO-8601 repetition interval accepted by Windows Task Scheduler 2.0.
    pub fn task_repetition_iso8601(self) -> &'static str {
        match self {
            Self::Every30Minutes => "PT30M",
            Self::Hourly => "PT1H",
            Self::Every6Hours => "PT6H",
            Self::Every12Hours => "PT12H",
            Self::Daily => "P1D",
            Self::Weekly => "P7D",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct TimeSyncConfig {
    pub source: TimeSyncSource,
    pub custom_server: String,
    pub automatic: bool,
    pub interval: TimeSyncInterval,
}

impl Default for TimeSyncConfig {
    fn default() -> Self {
        Self {
            source: TimeSyncSource::AutoChina,
            custom_server: String::new(),
            automatic: false,
            interval: TimeSyncInterval::Every6Hours,
        }
    }
}

impl TimeSyncConfig {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn candidate_servers(&self) -> Result<Vec<String>, String> {
        validate_config(self)?;
        if self.source == TimeSyncSource::Custom {
            Ok(vec![self.custom_server.trim().to_string()])
        } else {
            Ok(self
                .source
                .preset_hosts()
                .iter()
                .map(|host| (*host).to_string())
                .collect())
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncMeasurement {
    pub server: String,
    pub resolved_ip: String,
    pub stratum: u8,
    pub rtt_ms: u32,
    pub offset_ms: i64,
    pub target_utc: DateTime<Utc>,
    pub measured_at: Instant,
}

impl SyncMeasurement {
    /// Compensate for the elapsed wall time between measurement and clock write.
    pub fn current_target_utc(&self) -> DateTime<Utc> {
        let elapsed = chrono::Duration::from_std(self.measured_at.elapsed())
            .unwrap_or_else(|_| chrono::Duration::zero());
        self.target_utc + elapsed
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SyncTrigger {
    Manual,
    Scheduled,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncRecord {
    pub synced_at_utc: DateTime<Utc>,
    pub server: String,
    pub resolved_ip: String,
    pub stratum: u8,
    pub rtt_ms: u32,
    pub offset_ms: i64,
    pub trigger: SyncTrigger,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct SyncState {
    pub last_success: Option<SyncRecord>,
    pub last_error: Option<String>,
    pub last_attempt_utc: Option<DateTime<Utc>>,
}

pub fn state_path() -> PathBuf {
    crate::config::data_dir().join("time_sync_state.json")
}

pub fn load_state(path: &Path) -> SyncState {
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub fn save_state(path: &Path, state: &SyncState) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(state).map_err(|e| e.to_string())?;
    crate::config::atomic_write(path, &bytes)
}

pub fn validate_config(config: &TimeSyncConfig) -> Result<(), String> {
    let custom = config.custom_server.trim();
    if config.source == TimeSyncSource::Custom || !custom.is_empty() {
        parse_server_endpoint(custom)?;
    }
    Ok(())
}

pub fn parse_server_endpoint(raw: &str) -> Result<(String, u16), String> {
    let text = raw.trim();
    if text.is_empty() {
        return Err("请填写自定义 NTP 服务器地址".into());
    }
    if text.len() > 253
        || text
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '/' | '\\' | '"' | '\''))
    {
        return Err("NTP 服务器地址格式无效".into());
    }
    if let Some(after_open) = text.strip_prefix('[') {
        let Some((inside, rest)) = after_open.split_once(']') else {
            return Err("IPv6 地址缺少闭合括号 ]".into());
        };
        inside
            .parse::<Ipv6Addr>()
            .map_err(|_| "IPv6 地址格式无效".to_string())?;
        let port = if rest.is_empty() {
            NTP_DEFAULT_PORT
        } else if let Some(port_text) = rest.strip_prefix(':') {
            parse_port(port_text)?
        } else {
            return Err("NTP 服务器地址端口格式无效".into());
        };
        return Ok((inside.to_string(), port));
    }
    if text.parse::<Ipv6Addr>().is_ok() {
        return Ok((text.to_string(), NTP_DEFAULT_PORT));
    }
    let (host, port) = match text.rsplit_once(':') {
        Some((host, port_text)) => (host, parse_port(port_text)?),
        None => (text, NTP_DEFAULT_PORT),
    };
    validate_host(host)?;
    Ok((host.to_string(), port))
}

fn parse_port(text: &str) -> Result<u16, String> {
    let port: u16 = text
        .parse()
        .map_err(|_| "NTP 端口应为 1–65535 的整数".to_string())?;
    if port == 0 {
        return Err("NTP 端口应为 1–65535 的整数".into());
    }
    Ok(port)
}

fn validate_host(host: &str) -> Result<(), String> {
    if host.is_empty() || host.len() > 253 {
        return Err("NTP 服务器主机名无效".into());
    }
    if host.parse::<IpAddr>().is_ok() {
        return Ok(());
    }
    if host.starts_with('.') || host.ends_with('.') || host.contains("..") {
        return Err("NTP 服务器主机名无效".into());
    }
    for label in host.split('.') {
        if label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err("NTP 服务器主机名只能包含字母、数字、连字符和点".into());
        }
    }
    Ok(())
}

pub fn query_config(config: &TimeSyncConfig) -> Result<SyncMeasurement, String> {
    let servers = config.candidate_servers()?;
    query_servers(&servers, DEFAULT_TIMEOUT)
}

pub fn query_servers(servers: &[String], timeout: Duration) -> Result<SyncMeasurement, String> {
    if servers.is_empty() {
        return Err("未配置可用的对时节点".into());
    }
    let mut errors = Vec::new();
    for server in servers {
        match query_endpoint(server, timeout) {
            Ok(measurement) => return Ok(measurement),
            Err(error) => errors.push(format!("{server}: {error}")),
        }
    }
    if errors.len() == 1 {
        Err(errors.remove(0))
    } else {
        Err(format!("全部对时节点均失败（{}）", errors.join("；")))
    }
}

pub fn query_endpoint(server: &str, timeout: Duration) -> Result<SyncMeasurement, String> {
    let (host, port) = parse_server_endpoint(server)?;
    let resolved: Vec<SocketAddr> = (host.as_str(), port)
        .to_socket_addrs()
        .map_err(|e| format!("DNS 解析失败：{e}"))?
        .collect();
    if resolved.is_empty() {
        return Err("DNS 未返回任何地址".into());
    }
    // Prefer IPv4 first on dual-stack hosts, then fall back to IPv6.
    let mut ordered = Vec::with_capacity(resolved.len());
    ordered.extend(resolved.iter().copied().filter(SocketAddr::is_ipv4));
    ordered.extend(resolved.iter().copied().filter(SocketAddr::is_ipv6));

    let mut last_error = String::from("请求超时");
    for addr in ordered.into_iter().take(MAX_IPS_PER_HOST) {
        match query_socket_addr(server, addr, timeout) {
            Ok(measurement) => return Ok(measurement),
            Err(error) => last_error = error,
        }
    }
    Err(last_error)
}

pub fn query_socket_addr(
    server_label: &str,
    addr: SocketAddr,
    timeout: Duration,
) -> Result<SyncMeasurement, String> {
    let bind_addr = if addr.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    };
    let socket = UdpSocket::bind(bind_addr).map_err(|e| format!("创建 UDP 套接字失败：{e}"))?;
    socket
        .set_read_timeout(Some(timeout))
        .map_err(|e| format!("设置超时失败：{e}"))?;
    socket
        .set_write_timeout(Some(timeout))
        .map_err(|e| format!("设置超时失败：{e}"))?;
    socket
        .connect(addr)
        .map_err(|e| format!("连接对时节点失败：{e}"))?;

    let nonce = generate_transmit_stamp();
    let request = build_request(nonce);

    let send_instant = Instant::now();
    socket
        .send(&request)
        .map_err(|e| format!("发送 NTP 请求失败：{e}"))?;

    let mut buffer = [0u8; 128];
    let len = socket
        .recv(&mut buffer)
        .map_err(|e| format!("接收 NTP 响应超时或失败：{e}"))?;
    let elapsed = send_instant.elapsed();
    let local_recv_utc = Utc::now();
    let measured_at = Instant::now();

    parse_response(
        server_label,
        addr.ip(),
        &buffer[..len],
        nonce,
        elapsed,
        local_recv_utc,
        measured_at,
    )
}

fn generate_transmit_stamp() -> [u8; 8] {
    let mut bytes = [0u8; 8];
    if getrandom::fill(&mut bytes).is_ok() && bytes != [0u8; 8] {
        return bytes;
    }
    let now = Utc::now();
    let secs = (now.timestamp().wrapping_add(NTP_UNIX_OFFSET)) as u32;
    let frac = ((u64::from(now.timestamp_subsec_nanos()) << 32) / 1_000_000_000) as u32 | 1;
    bytes[0..4].copy_from_slice(&secs.to_be_bytes());
    bytes[4..8].copy_from_slice(&frac.to_be_bytes());
    bytes
}

fn build_request(transmit_stamp: [u8; 8]) -> [u8; NTP_PACKET_LEN] {
    let mut packet = [0u8; NTP_PACKET_LEN];
    // LI = 0 (no warning), VN = 4 (NTPv4), Mode = 3 (client)
    packet[0] = 0x23;
    packet[40..48].copy_from_slice(&transmit_stamp);
    packet
}

fn ntp_timestamp_to_unix_secs(sec: u32, frac: u32) -> f64 {
    // Handle NTP Era 0 (1900..2036) and Era 1 (2036..2104) rollover safely.
    let ntp_secs = if sec < 0x8000_0000 {
        i64::from(sec) + NTP_ERA_SECONDS
    } else {
        i64::from(sec)
    };
    let unix_secs = ntp_secs - NTP_UNIX_OFFSET;
    unix_secs as f64 + f64::from(frac) / 4_294_967_296.0
}

fn unix_secs_to_utc(unix_secs: f64) -> Result<DateTime<Utc>, String> {
    if !unix_secs.is_finite() {
        return Err("对时节点返回了无效时间戳".into());
    }
    let secs = unix_secs.floor() as i64;
    let nanos = ((unix_secs - secs as f64) * 1_000_000_000.0)
        .round()
        .clamp(0.0, 999_999_999.0) as u32;
    let dt = Utc
        .timestamp_opt(secs, nanos)
        .single()
        .ok_or_else(|| "对时节点返回的时间超出有效范围".to_string())?;
    if !(MIN_VALID_YEAR..=MAX_VALID_YEAR).contains(&dt.year()) {
        return Err(format!(
            "对时节点返回了异常年份（{}），已拒绝校准",
            dt.year()
        ));
    }
    Ok(dt)
}

fn parse_response(
    server_label: &str,
    resolved_ip: IpAddr,
    packet: &[u8],
    expected_originate: [u8; 8],
    elapsed: Duration,
    local_recv_utc: DateTime<Utc>,
    measured_at: Instant,
) -> Result<SyncMeasurement, String> {
    if packet.len() < NTP_PACKET_LEN {
        return Err(format!("NTP 响应报文长度不足（{} 字节）", packet.len()));
    }
    let li = (packet[0] >> 6) & 0x03;
    let mode = packet[0] & 0x07;
    let stratum = packet[1];

    if mode != 4 {
        return Err(format!("NTP 响应模式无效（mode={mode}）"));
    }
    if stratum == 0 {
        let code: String = packet[12..16]
            .iter()
            .filter(|b| b.is_ascii_graphic())
            .map(|&b| b as char)
            .collect();
        return Err(if code.is_empty() {
            "对时节点拒绝服务（Kiss-o'-Death）".into()
        } else {
            format!("对时节点拒绝服务（{code}）")
        });
    }
    if li == 3 || stratum > 15 {
        return Err("对时节点当前未处于同步状态".into());
    }
    if packet[24..32] != expected_originate {
        return Err("NTP 响应校验失败（Originate Timestamp 不匹配）".into());
    }

    let rx_sec = u32::from_be_bytes(packet[32..36].try_into().unwrap());
    let rx_frac = u32::from_be_bytes(packet[36..40].try_into().unwrap());
    let tx_sec = u32::from_be_bytes(packet[40..44].try_into().unwrap());
    let tx_frac = u32::from_be_bytes(packet[44..48].try_into().unwrap());
    if rx_sec == 0 || tx_sec == 0 {
        return Err("对时节点返回了空时间戳".into());
    }

    let t2 = ntp_timestamp_to_unix_secs(rx_sec, rx_frac);
    let t3 = ntp_timestamp_to_unix_secs(tx_sec, tx_frac);
    let elapsed_secs = elapsed.as_secs_f64();
    let server_proc = (t3 - t2).max(0.0);
    let rtt_secs = (elapsed_secs - server_proc).max(0.0);
    let target_unix = t3 + rtt_secs / 2.0;
    let target_utc = unix_secs_to_utc(target_unix)?;

    let local_recv_unix =
        local_recv_utc.timestamp() as f64 + f64::from(local_recv_utc.timestamp_subsec_nanos()) / 1e9;
    let offset_ms = ((target_unix - local_recv_unix) * 1000.0).round() as i64;
    let rtt_ms = (elapsed_secs * 1000.0).round().clamp(0.0, u32::MAX as f64) as u32;

    Ok(SyncMeasurement {
        server: server_label.to_string(),
        resolved_ip: resolved_ip.to_string(),
        stratum,
        rtt_ms,
        offset_ms,
        target_utc,
        measured_at,
    })
}

pub fn format_offset(offset_ms: i64) -> String {
    let sign = if offset_ms > 0 {
        "+"
    } else if offset_ms < 0 {
        "-"
    } else {
        ""
    };
    let abs = offset_ms.unsigned_abs();
    if abs >= 1000 {
        format!("{sign}{:.2} s", abs as f64 / 1000.0)
    } else {
        format!("{sign}{abs} ms")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    fn unix_to_ntp_bytes(unix_secs: f64) -> [u8; 8] {
        let whole = unix_secs.floor() as i64;
        let frac = ((unix_secs - whole as f64) * 4_294_967_296.0).round() as u32;
        let ntp_sec = (whole + NTP_UNIX_OFFSET) as u32;
        let mut out = [0u8; 8];
        out[0..4].copy_from_slice(&ntp_sec.to_be_bytes());
        out[4..8].copy_from_slice(&frac.to_be_bytes());
        out
    }

    fn spawn_mock_ntp(
        respond: impl FnOnce([u8; NTP_PACKET_LEN]) -> Option<Vec<u8>> + Send + 'static,
    ) -> (SocketAddr, thread::JoinHandle<()>) {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = server.local_addr().unwrap();
        server
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let handle = thread::spawn(move || {
            let mut buf = [0u8; NTP_PACKET_LEN];
            if let Ok((len, peer)) = server.recv_from(&mut buf)
                && len >= NTP_PACKET_LEN
                && let Some(reply) = respond(buf)
            {
                let _ = server.send_to(&reply, peer);
            }
        });
        (addr, handle)
    }

    #[test]
    fn parses_valid_sntp_response_and_calculates_offset() {
        let nonce = [0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88];
        let local_recv = Utc.with_ymd_and_hms(2026, 12, 24, 8, 0, 0).unwrap();
        let server_unix = local_recv.timestamp() as f64 + 1.25; // server is +1250 ms ahead
        let mut pkt = [0u8; NTP_PACKET_LEN];
        pkt[0] = (4 << 3) | 4; // LI=0, VN=4, Mode=4
        pkt[1] = 2; // Stratum 2
        pkt[24..32].copy_from_slice(&nonce);
        pkt[32..40].copy_from_slice(&unix_to_ntp_bytes(server_unix - 0.01));
        pkt[40..48].copy_from_slice(&unix_to_ntp_bytes(server_unix));

        let m = parse_response(
            "ntp.tencent.com",
            "106.55.184.199".parse().unwrap(),
            &pkt,
            nonce,
            Duration::from_millis(30),
            local_recv,
            Instant::now(),
        )
        .unwrap();

        assert_eq!(m.stratum, 2);
        assert_eq!(m.rtt_ms, 30);
        // server_proc = 10ms, rtt = 20ms, half-rtt = 10ms -> target = server_unix + 10ms -> +1260ms
        assert_eq!(m.offset_ms, 1260);
        assert_eq!(m.target_utc.year(), 2026);
    }

    #[test]
    fn handles_ntp_era_rollover_past_2036() {
        let dt_2040 = Utc.with_ymd_and_hms(2040, 6, 15, 12, 30, 0).unwrap();
        let bytes = unix_to_ntp_bytes(dt_2040.timestamp() as f64);
        let sec = u32::from_be_bytes(bytes[0..4].try_into().unwrap());
        let frac = u32::from_be_bytes(bytes[4..8].try_into().unwrap());
        assert!(sec < 0x8000_0000);
        let roundtrip = unix_secs_to_utc(ntp_timestamp_to_unix_secs(sec, frac)).unwrap();
        assert_eq!(roundtrip, dt_2040);
    }

    #[test]
    fn rejects_kod_unsynced_mismatched_originate_and_out_of_range_year() {
        let nonce = [1, 2, 3, 4, 5, 6, 7, 8];
        let now = Utc::now();
        let valid_stamp = unix_to_ntp_bytes(now.timestamp() as f64);

        let base = || {
            let mut pkt = [0u8; NTP_PACKET_LEN];
            pkt[0] = 0x24;
            pkt[1] = 2;
            pkt[24..32].copy_from_slice(&nonce);
            pkt[32..40].copy_from_slice(&valid_stamp);
            pkt[40..48].copy_from_slice(&valid_stamp);
            pkt
        };

        let mut kod = base();
        kod[1] = 0;
        kod[12..16].copy_from_slice(b"RATE");
        let err = parse_response(
            "s",
            "127.0.0.1".parse().unwrap(),
            &kod,
            nonce,
            Duration::from_millis(10),
            now,
            Instant::now(),
        )
        .unwrap_err();
        assert!(err.contains("RATE"), "{err}");

        let mut alarm = base();
        alarm[0] = (3 << 6) | (4 << 3) | 4;
        assert!(parse_response(
            "s",
            "127.0.0.1".parse().unwrap(),
            &alarm,
            nonce,
            Duration::from_millis(10),
            now,
            Instant::now(),
        )
        .is_err());

        let mut bad_orig = base();
        bad_orig[24] ^= 0xff;
        assert!(parse_response(
            "s",
            "127.0.0.1".parse().unwrap(),
            &bad_orig,
            nonce,
            Duration::from_millis(10),
            now,
            Instant::now(),
        )
        .is_err());

        let mut bad_year = base();
        let old = unix_to_ntp_bytes(Utc.with_ymd_and_hms(2015, 1, 1, 0, 0, 0).unwrap().timestamp() as f64);
        bad_year[32..40].copy_from_slice(&old);
        bad_year[40..48].copy_from_slice(&old);
        assert!(parse_response(
            "s",
            "127.0.0.1".parse().unwrap(),
            &bad_year,
            nonce,
            Duration::from_millis(10),
            now,
            Instant::now(),
        )
        .is_err());
    }

    #[test]
    fn fails_over_to_second_server_when_first_times_out() {
        let (silent_addr, h1) = spawn_mock_ntp(|_| None);
        let (good_addr, h2) = spawn_mock_ntp(move |req| {
            let target = Utc::now() + chrono::Duration::milliseconds(420);
            let mut reply = vec![0u8; NTP_PACKET_LEN];
            reply[0] = 0x24;
            reply[1] = 2;
            reply[24..32].copy_from_slice(&req[40..48]);
            let stamp = unix_to_ntp_bytes(
                target.timestamp() as f64 + f64::from(target.timestamp_subsec_nanos()) / 1e9,
            );
            reply[32..40].copy_from_slice(&stamp);
            reply[40..48].copy_from_slice(&stamp);
            Some(reply)
        });

        let servers = vec![silent_addr.to_string(), good_addr.to_string()];
        let m = query_servers(&servers, Duration::from_millis(150)).unwrap();
        assert_eq!(m.server, good_addr.to_string());
        assert_eq!(m.stratum, 2);
        assert!((m.offset_ms - 420).abs() < 150, "offset={}", m.offset_ms);

        let _ = h1.join();
        let _ = h2.join();
    }

    #[test]
    fn validates_custom_server_endpoints() {
        assert_eq!(
            parse_server_endpoint("ntp.tencent.com").unwrap(),
            ("ntp.tencent.com".into(), 123)
        );
        assert_eq!(
            parse_server_endpoint("ntp.aliyun.com:1234").unwrap(),
            ("ntp.aliyun.com".into(), 1234)
        );
        assert_eq!(
            parse_server_endpoint("106.55.184.199").unwrap(),
            ("106.55.184.199".into(), 123)
        );
        assert_eq!(
            parse_server_endpoint("[::1]:1230").unwrap(),
            ("::1".into(), 1230)
        );
        for bad in [
            "",
            "   ",
            "http://ntp.aliyun.com",
            "ntp.aliyun.com:0",
            "ntp.aliyun.com:70000",
            "-bad.example.com",
            "bad..example.com",
            "ntp.aliyun.com;whoami",
            "ntp.aliyun.com \"--arg\"",
        ] {
            assert!(parse_server_endpoint(bad).is_err(), "expected error for {bad}");
        }
    }

    #[test]
    fn sync_state_round_trips_on_disk() {
        let dir = std::env::temp_dir().join(format!("litetray-timesync-{}", std::process::id()));
        let path = dir.join("time_sync_state.json");
        let state = SyncState {
            last_success: Some(SyncRecord {
                synced_at_utc: Utc.with_ymd_and_hms(2026, 12, 24, 10, 0, 0).unwrap(),
                server: "ntp.tencent.com".into(),
                resolved_ip: "106.55.184.199".into(),
                stratum: 2,
                rtt_ms: 18,
                offset_ms: -42,
                trigger: SyncTrigger::Manual,
            }),
            last_error: None,
            last_attempt_utc: Some(Utc.with_ymd_and_hms(2026, 12, 24, 10, 0, 0).unwrap()),
        };
        save_state(&path, &state).unwrap();
        assert_eq!(load_state(&path), state);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn formats_offsets_cleanly() {
        assert_eq!(format_offset(0), "0 ms");
        assert_eq!(format_offset(42), "+42 ms");
        assert_eq!(format_offset(-125), "-125 ms");
        assert_eq!(format_offset(1540), "+1.54 s");
        assert_eq!(format_offset(-2300), "-2.30 s");
    }

    #[test]
    #[ignore = "live NTP network query"]
    fn live_china_ntp_query() {
        for source in [
            TimeSyncSource::AutoChina,
            TimeSyncSource::Tencent,
            TimeSyncSource::Aliyun,
        ] {
            let cfg = TimeSyncConfig {
                source,
                ..Default::default()
            };
            let m = query_config(&cfg).unwrap_or_else(|e| panic!("{source:?} failed: {e}"));
            println!(
                "{source:?} -> {} ({}) stratum={} rtt={}ms offset={}",
                m.server,
                m.resolved_ip,
                m.stratum,
                m.rtt_ms,
                format_offset(m.offset_ms)
            );
            assert!((1..=15).contains(&m.stratum));
        }
    }
}
