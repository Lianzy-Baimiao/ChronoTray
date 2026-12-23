//! Protocol for Windows 10 classic taskbar clock width reservation.
//! Each horizontal clock requests a minimum width in physical pixels.
//! Explorer owns the surrounding taskbar layout and native minimum size.
use crate::{MAX_REQUEST, VERSION, clock::Owner};
use serde::{Deserialize, Serialize};

pub const CLASSIC_PREPARE_TAG: usize = 0x4c544120;
pub const CLASSIC_REPLY_TAG: usize = 0x4c544121;
pub const CLASSIC_COMMAND_TAG: usize = 0x4c544122;
pub const MIRROR_CLASS: &str = "ChronoTray.ClassicTray.1";
pub const CLASSIC_RECEIVER_CLASS: &str = "LiteTray.ClassicReceiver.v1";

pub const MIN_CLOCK_WIDTH: u32 = 40;
// Fixed width is configured in DIP. Allow 600 DIP at up to 500% scaling.
pub const MAX_CLOCK_WIDTH: u32 = 3000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub taskbar: u64,
    pub clock: u64,
    pub secondary: bool,
    pub mirror: bool,
    pub width: u32,
}

impl Target {
    pub fn validate(&self) -> Result<(), String> {
        if self.taskbar == 0 || self.clock == 0 || (self.mirror && !self.secondary) {
            return Err("经典任务栏时钟窗口无效".into());
        }
        if self.width != 0 && !(MIN_CLOCK_WIDTH..=MAX_CLOCK_WIDTH).contains(&self.width) {
            return Err("经典任务栏时钟宽度超出范围".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prepare {
    pub version: u32,
    pub owner: Owner,
    pub targets: Vec<Target>,
}

impl Prepare {
    pub fn validate(&self) -> Result<(), String> {
        if self.version != VERSION || self.targets.is_empty() || self.targets.len() > 16 {
            return Err("经典任务栏准备请求无效".into());
        }
        self.owner.validate()?;
        let mut primary_count = 0usize;
        for (i, target) in self.targets.iter().enumerate() {
            target.validate()?;
            if !target.secondary {
                primary_count += 1;
                if primary_count > 1 {
                    return Err("经典任务栏主屏目标重复".into());
                }
            }
            if self.targets[..i]
                .iter()
                .any(|t| t.clock == target.clock || t.taskbar == target.taskbar)
            {
                return Err("经典任务栏时钟目标重复".into());
            }
        }
        Ok(())
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.is_empty() || bytes.len() > MAX_REQUEST {
            return Err("经典任务栏准备请求尺寸无效".into());
        }
        let request: Self =
            serde_json::from_slice(bytes).map_err(|_| "经典任务栏准备请求格式无效")?;
        request.validate()?;
        Ok(request)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reply {
    pub version: u32,
    pub owner: Owner,
    pub endpoint: u64,
    pub attached: Vec<u64>,
    pub error: Option<String>,
}

impl Reply {
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.is_empty() || bytes.len() > MAX_REQUEST {
            return Err("经典任务栏响应尺寸无效".into());
        }
        let reply: Self = serde_json::from_slice(bytes).map_err(|_| "经典任务栏响应格式无效")?;
        if reply.version != VERSION {
            return Err("经典任务栏响应版本不匹配".into());
        }
        reply.owner.validate()?;
        Ok(reply)
    }

    pub fn validate(&self, request: &Prepare) -> Result<(), String> {
        if self.version != VERSION || self.owner != request.owner {
            return Err("经典任务栏响应身份不匹配".into());
        }
        if let Some(error) = &self.error {
            if self.endpoint != 0 || !self.attached.is_empty() || error.len() > 4096 {
                return Err("经典任务栏错误响应无效".into());
            }
            return Err(error.clone());
        }
        if self.endpoint == 0 || self.attached.is_empty() {
            return Err("经典任务栏未返回有效端点".into());
        }
        for (i, clock) in self.attached.iter().enumerate() {
            if !request.targets.iter().any(|t| t.clock == *clock)
                || self.attached[..i].contains(clock)
            {
                return Err("经典任务栏响应包含未请求的时钟窗口".into());
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Width {
    pub clock: u64,
    pub width: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Action {
    SetWidths { widths: Vec<Width> },
    Heartbeat,
    Stop,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    pub version: u32,
    pub owner: Owner,
    pub sequence: u64,
    pub action: Action,
}

impl Command {
    pub fn validate(&self) -> Result<(), String> {
        if self.version != VERSION || self.sequence == 0 {
            return Err("经典任务栏命令无效".into());
        }
        self.owner.validate()?;
        if let Action::SetWidths { widths } = &self.action {
            if widths.is_empty() || widths.len() > 16 {
                return Err("经典任务栏宽度列表无效".into());
            }
            for (i, item) in widths.iter().enumerate() {
                if item.clock == 0
                    || (item.width != 0
                        && !(MIN_CLOCK_WIDTH..=MAX_CLOCK_WIDTH).contains(&item.width))
                {
                    return Err("经典任务栏宽度值无效".into());
                }
                if widths[..i].iter().any(|prev| prev.clock == item.clock) {
                    return Err("经典任务栏宽度目标重复".into());
                }
            }
        }
        Ok(())
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.is_empty() || bytes.len() > MAX_REQUEST {
            return Err("经典任务栏命令尺寸无效".into());
        }
        let command: Self = serde_json::from_slice(bytes).map_err(|_| "经典任务栏命令格式无效")?;
        command.validate()?;
        Ok(command)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owner() -> Owner {
        Owner {
            nonce: 7,
            process_id: 42,
            receiver: 100,
        }
    }

    #[test]
    fn classic_protocol_validates_bounds_and_rejects_duplicates() {
        let req = Prepare {
            version: VERSION,
            owner: owner(),
            targets: vec![Target {
                taskbar: 10,
                clock: 20,
                secondary: false,
                mirror: false,
                width: 140,
            }],
        };
        let mut tray = req.targets[0].clone();
        tray.mirror = true;
        assert!(tray.validate().is_err());
        tray.secondary = true;
        tray.width = 0;
        assert!(tray.validate().is_ok());
        let bytes = serde_json::to_vec(&req).unwrap();
        assert_eq!(Prepare::decode(&bytes).unwrap(), req);

        let dup = Prepare {
            targets: vec![req.targets[0].clone(), req.targets[0].clone()],
            ..req.clone()
        };
        assert!(dup.validate().is_err());

        let too_wide = Prepare {
            targets: vec![Target {
                width: MAX_CLOCK_WIDTH + 1,
                ..req.targets[0].clone()
            }],
            ..req.clone()
        };
        assert!(too_wide.validate().is_err());

        let reply = Reply {
            version: VERSION,
            owner: owner(),
            endpoint: 30,
            attached: vec![20],
            error: None,
        };
        assert!(reply.validate(&req).is_ok());

        let cmd = Command {
            version: VERSION,
            owner: owner(),
            sequence: 1,
            action: Action::SetWidths {
                widths: vec![Width {
                    clock: 20,
                    width: 180,
                }],
            },
        };
        let cmd_bytes = serde_json::to_vec(&cmd).unwrap();
        assert_eq!(Command::decode(&cmd_bytes).unwrap(), cmd);

        // Duplicate taskbar and multiple primary targets are rejected.
        let dup_bar = Prepare {
            targets: vec![
                req.targets[0].clone(),
                Target {
                    taskbar: 10,
                    clock: 21,
                    secondary: true,
                    mirror: false,
                    width: 140,
                },
            ],
            ..req.clone()
        };
        assert!(dup_bar.validate().is_err());

        let two_primaries = Prepare {
            targets: vec![
                req.targets[0].clone(),
                Target {
                    taskbar: 11,
                    clock: 21,
                    secondary: false,
                    mirror: false,
                    width: 140,
                },
            ],
            ..req.clone()
        };
        assert!(two_primaries.validate().is_err());

        // SetWidths rejects empty and duplicate clock lists.
        let empty_widths = Command {
            action: Action::SetWidths { widths: Vec::new() },
            ..cmd.clone()
        };
        assert!(empty_widths.validate().is_err());
        let dup_widths = Command {
            action: Action::SetWidths {
                widths: vec![
                    Width {
                        clock: 20,
                        width: 140,
                    },
                    Width {
                        clock: 20,
                        width: 180,
                    },
                ],
            },
            ..cmd.clone()
        };
        assert!(dup_widths.validate().is_err());

        // Reply::decode validates size, JSON, version and owner.
        let reply_bytes = serde_json::to_vec(&reply).unwrap();
        assert_eq!(Reply::decode(&reply_bytes).unwrap(), reply);
        assert!(Reply::decode(&[]).is_err());
        assert!(Reply::decode(&vec![b' '; MAX_REQUEST + 1]).is_err());
    }
}
