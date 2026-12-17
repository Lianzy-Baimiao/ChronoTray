//! Evidence produced by the bundled symbol/ABI analyser for the current images.
//! File identity and every analysed byte are rechecked before native use.
use crate::{
    ModuleIdentity,
    compatibility::{Profile, Resolved, ResolvedTray, Role},
    pe,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const MAX_REPORT: usize = 64 * 1024 * 1024;

mod cfg;
pub use cfg::dispatch_override;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reference {
    pub path: String,
    pub sha256: String,
}
impl Reference {
    pub fn validate(&self) -> Result<(), String> {
        if self.path.is_empty()
            || self.path.len() > 32768
            || self.path.contains('\0')
            || self.sha256.len() != 64
            || !self.sha256.bytes().all(|c| c.is_ascii_hexdigit())
        {
            return Err("自动适配报告引用无效".into());
        }
        Ok(())
    }
    pub fn decode(&self, bytes: &[u8]) -> Result<Evidence, String> {
        self.validate()?;
        if format!("{:x}", Sha256::digest(bytes)) != self.sha256 {
            return Err("自动适配报告在准备后发生变化".into());
        }
        Evidence::decode(bytes)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    pub role: Role,
    pub rva: u32,
    pub bytes: Vec<u8>,
    #[serde(default)]
    pub relocations: Vec<u32>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capability {
    pub status: String,
    #[serde(default)]
    pub reason: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capabilities {
    pub clock: Capability,
    pub tray: Capability,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Helper {
    pub version: u32,
    pub source_sha256: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub schema: String,
    pub profile: Option<Profile>,
    pub checks: Vec<Check>,
    pub warnings: Vec<String>,
    pub capabilities: Capabilities,
    pub helper: Helper,
}
impl Evidence {
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.is_empty() || bytes.len() > MAX_REPORT {
            return Err("自动适配报告尺寸无效".into());
        }
        let evidence: Self =
            serde_json::from_slice(bytes).map_err(|e| format!("自动适配报告格式无效：{e}"))?;
        evidence.validate()?;
        Ok(evidence)
    }
    pub fn profile(&self) -> Result<&Profile, String> {
        self.profile.as_ref().ok_or_else(|| {
            self.capabilities
                .clock
                .reason
                .clone()
                .unwrap_or_else(|| "当前系统的宿主或 XAML source 结构未通过自动分析".into())
        })
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.schema != "litetray.adaptive.v1"
            || self.helper.version != 1
            || self.helper.source_sha256.len() != 64
            || !self
                .helper
                .source_sha256
                .bytes()
                .all(|c| c.is_ascii_hexdigit())
            || self.checks.len() > 512
            || self.warnings.len() > 32
            || self.warnings.iter().any(|w| w.len() > 4096)
        {
            return Err("自动适配报告版本或数量无效".into());
        }
        for capability in [&self.capabilities.clock, &self.capabilities.tray] {
            if !matches!(capability.status.as_str(), "available" | "unavailable")
                || capability.reason.as_ref().is_some_and(|r| r.len() > 4096)
            {
                return Err("自动适配能力报告无效".into());
            }
        }
        let Some(profile) = &self.profile else {
            if self.capabilities.clock.status == "available"
                || self.capabilities.tray.status == "available"
            {
                return Err("自动适配能力缺少结构证据".into());
            }
            return Ok(());
        };
        profile.validate()?;
        if self.capabilities.clock.status != "available"
            || (self.capabilities.tray.status == "available") != profile.tray.is_some()
        {
            return Err("自动适配能力与结构证据不一致".into());
        }
        let mut total = 0usize;
        for check in &self.checks {
            let module = check
                .role
                .module(profile)
                .ok_or("分析字节属于未启用的模块")?;
            total = total
                .checked_add(check.bytes.len())
                .ok_or("分析字节数量溢出")?;
            if check.bytes.is_empty()
                || check.bytes.len() > 65536
                || total > 16 * 1024 * 1024
                || check.rva < 4096
                || check
                    .rva
                    .checked_add(check.bytes.len() as u32)
                    .is_none_or(|end| end > module.identity.image_size)
                || check
                    .relocations
                    .windows(2)
                    .any(|w| w[0].saturating_add(8) > w[1])
                || check.relocations.iter().any(|r| {
                    r.checked_add(8)
                        .is_none_or(|end| end as usize > check.bytes.len())
                })
            {
                return Err("自动适配分析区域无效".into());
            }
        }
        for role in Role::ALL {
            if role.module(profile).is_some() && !self.checks.iter().any(|c| c.role == role) {
                return Err("自动适配模块缺少分析字节".into());
            }
        }
        for symbol in profile.host.symbols.iter().filter(|s| s.executable) {
            if !self.covers(Role::Taskbar, symbol.rva, &symbol.prologue) {
                return Err("宿主入口不属于自动适配分析范围".into());
            }
        }
        Ok(())
    }
    fn covers(&self, role: Role, rva: u32, bytes: &[u8]) -> bool {
        self.checks.iter().any(|check| {
            check.role == role
                && rva.checked_sub(check.rva).and_then(|offset| {
                    check
                        .bytes
                        .get(offset as usize..(offset as usize).checked_add(bytes.len())?)
                }) == Some(bytes)
        })
    }
    pub fn verify_image(&self, role: Role, bytes: &[u8]) -> Result<(), String> {
        let expected = role.module(self.profile()?).ok_or("未请求该自动适配模块")?;
        let actual = pe::identity(bytes)?;
        if !expected.matches(
            &actual.sha256,
            &ModuleIdentity {
                machine: actual.machine,
                image_size: actual.image_size,
                timestamp: actual.timestamp,
                pdb_guid: actual.pdb_guid,
                pdb_age: actual.pdb_age,
            },
        ) {
            return Err(format!("{} 已更新，需要重新自动适配", expected.name));
        }
        let relocations = relocations(bytes)?;
        for check in self.checks.iter().filter(|c| c.role == role) {
            if pe::rva_bytes(bytes, check.rva, check.bytes.len())?.0 != check.bytes {
                return Err("自动适配分析字节与系统文件不一致".into());
            }
            let end = check.rva + check.bytes.len() as u32;
            let inside: Vec<_> = relocations
                .iter()
                .copied()
                .filter(|r| *r < end && r.saturating_add(8) > check.rva)
                .collect();
            if inside
                .iter()
                .any(|r| *r < check.rva || r.saturating_add(8) > end)
                || inside.iter().map(|r| r - check.rva).collect::<Vec<_>>() != check.relocations
            {
                return Err("自动适配重定位范围与系统文件不一致".into());
            }
        }
        Ok(())
    }
    pub fn resolve(&self, tray: bool) -> Result<Resolved, String> {
        self.validate()?;
        let profile = self.profile()?;
        if tray && profile.tray.is_none() {
            return Err("当前自动分析尚未得到托盘复制能力".into());
        }
        Ok(Resolved {
            id: profile.id.clone(),
            taskbar: profile.taskbar.clone(),
            shell: profile.shell.clone(),
            host: profile.host.clone(),
            source: profile.source.clone(),
            topology: profile.topology,
            notification_area: profile.notification_area.clone(),
            tray: if tray {
                profile.tray_evidence()?.map(|t| ResolvedTray {
                    module: t.module.clone(),
                    abi: t.abi,
                    geometry: t.geometry,
                    entries: t.entries.clone(),
                })
            } else {
                None
            },
        })
    }
}

/// DIR64 locations are derived independently from the image, never trusted
/// from the analyser. Absolute padding entries do not relocate data.
fn relocations(bytes: &[u8]) -> Result<Vec<u32>, String> {
    let read = |at: usize| -> Result<u32, String> {
        Ok(u32::from_le_bytes(
            bytes
                .get(at..at.checked_add(4).ok_or("PE 地址溢出")?)
                .ok_or("PE 重定位头被截断")?
                .try_into()
                .map_err(|_| "PE 重定位头无效")?,
        ))
    };
    let pe = read(0x3c)? as usize;
    let directory = pe.checked_add(24 + 112 + 5 * 8).ok_or("PE 地址溢出")?;
    let (rva, size) = (read(directory)?, read(directory + 4)?);
    if rva == 0 && size == 0 {
        return Ok(vec![]);
    }
    let table = pe::rva_bytes(bytes, rva, size as usize)?.0;
    let mut offset = 0;
    let mut result = Vec::new();
    while offset < table.len() {
        let header = table.get(offset..offset + 8).ok_or("重定位块被截断")?;
        let page = u32::from_le_bytes(header[..4].try_into().unwrap());
        let size = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
        if size < 8 || !size.is_multiple_of(2) {
            return Err("重定位块尺寸无效".into());
        }
        for entry in table
            .get(offset + 8..offset.checked_add(size).ok_or("重定位溢出")?)
            .ok_or("重定位块越界")?
            .chunks_exact(2)
        {
            let entry = u16::from_le_bytes([entry[0], entry[1]]);
            match entry >> 12 {
                0 => (),
                10 => result.push(
                    page.checked_add(u32::from(entry & 0xfff))
                        .ok_or("重定位地址溢出")?,
                ),
                _ => return Err("自动适配遇到未知 x64 重定位类型".into()),
            }
        }
        offset += size;
    }
    result.sort_unstable();
    if result.windows(2).any(|w| w[0].saturating_add(8) > w[1]) {
        return Err("重定位项重叠".into());
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (Evidence, Vec<u8>) {
        let mut bytes = pe::fixture();
        let mut host = crate::tests::layout();
        for symbol in host.symbols.iter_mut() {
            symbol.section_size = 0x600;
            if symbol.executable {
                let offset = (0x200 + symbol.rva - 0x1000) as usize;
                bytes[offset..offset + 16].copy_from_slice(&symbol.prologue);
            }
        }
        let image = pe::identity(&bytes).unwrap();
        let mut profile = crate::compatibility::profiles().unwrap()[0].clone();
        let identity = ModuleIdentity {
            machine: image.machine,
            timestamp: image.timestamp,
            image_size: image.image_size,
            pdb_guid: image.pdb_guid,
            pdb_age: image.pdb_age,
        };
        profile.taskbar.identity = identity.clone();
        profile.taskbar.sha256 = image.sha256.clone();
        profile.shell.identity = identity.clone();
        profile.shell.sha256 = image.sha256;
        profile.tray = None;
        profile.tray_abi = None;
        profile.tray_geometry = None;
        profile.tray_entries = None;
        profile.notification_area = None;
        host.module = identity;
        profile.host = host;
        profile.source.child_vtable_rva = 0x2000;
        profile.source.factory_vtable_rva = Some(0x2080);
        let mut checks = profile
            .host
            .symbols
            .iter()
            .filter(|s| s.executable)
            .map(|s| Check {
                role: Role::Taskbar,
                rva: s.rva,
                bytes: s.prologue.clone(),
                relocations: vec![],
            })
            .collect::<Vec<_>>();
        checks.push(Check {
            role: Role::Shell,
            rva: 0x2050,
            bytes: vec![0; 16],
            relocations: vec![],
        });
        (
            Evidence {
                schema: "litetray.adaptive.v1".into(),
                profile: Some(profile),
                checks,
                warnings: vec![],
                capabilities: Capabilities {
                    clock: Capability {
                        status: "available".into(),
                        reason: None,
                    },
                    tray: Capability {
                        status: "unavailable".into(),
                        reason: Some("no tray proof".into()),
                    },
                },
                helper: Helper {
                    version: 1,
                    source_sha256: "a".repeat(64),
                },
            },
            bytes,
        )
    }
    #[test]
    fn adaptive_evidence_rechecks_images_bytes_roles_and_report_digest() {
        let (evidence, bytes) = fixture();
        evidence.validate().unwrap();
        evidence.verify_image(Role::Taskbar, &bytes).unwrap();
        evidence.verify_image(Role::Shell, &bytes).unwrap();
        assert!(evidence.resolve(false).unwrap().tray.is_none());
        assert!(evidence.resolve(true).is_err());
        let serialized = serde_json::to_vec(&evidence).unwrap();
        let reference = Reference {
            path: "C:/probe.json".into(),
            sha256: format!("{:x}", Sha256::digest(&serialized)),
        };
        reference.decode(&serialized).unwrap();
        let mut changed = bytes.clone();
        changed[0x300] ^= 1;
        assert!(evidence.verify_image(Role::Taskbar, &changed).is_err());
        let mut wrong = evidence.clone();
        wrong.checks[0].bytes[0] ^= 1;
        assert!(wrong.verify_image(Role::Taskbar, &bytes).is_err());
        assert!(
            reference
                .decode(&serde_json::to_vec(&wrong).unwrap())
                .is_err()
        );
        let mut wrong = evidence.clone();
        wrong.checks.retain(|c| c.role != Role::Shell);
        assert!(wrong.validate().is_err());
        let mut wrong = evidence;
        wrong.checks[0].relocations.push(0);
        assert!(wrong.verify_image(Role::Taskbar, &bytes).is_err());
    }
    #[test]
    fn malformed_or_incomplete_adaptive_evidence_cannot_claim_features() {
        let (original, _) = fixture();
        for mutation in 0..6 {
            let mut evidence = original.clone();
            match mutation {
                0 => evidence.profile = None,
                1 => evidence.capabilities.tray.status = "available".into(),
                2 => evidence.checks[0].rva = u32::MAX,
                3 => evidence.checks[0].bytes.clear(),
                4 => evidence.checks[0].relocations = vec![10],
                _ => evidence.checks[0].bytes[0] ^= 1,
            }
            assert!(evidence.validate().is_err(), "mutation {mutation}");
        }
    }
}
