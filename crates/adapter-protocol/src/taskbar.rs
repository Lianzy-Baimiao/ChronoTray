//! Two-phase taskbar clock activation. Prepare captures originals but performs
//! no writes; only an authenticated Start sent to its endpoint can activate it.
use crate::{
    HostLayout, MAX_REQUEST, VERSION,
    clock::Owner,
    routing::{Options, Plan, Route},
};
use serde::{Deserialize, Serialize};
pub const PREPARE_TAG: usize = 0x4c544110;
pub const REPLY_TAG: usize = 0x4c544111;
pub const STATUS_TAG: usize = 0x4c544112;
pub const RECEIVER_CLASS: &str = "LiteTray.TaskbarClockReceiver.v1";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prepare {
    pub version: u32,
    pub owner: Owner,
    pub layout: HostLayout,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adaptive: Option<crate::adaptive::Reference>,
    pub routes: Vec<Route>,
    pub custom_calendar: bool,
    #[serde(default)]
    pub volume_scroll: bool,
    #[serde(default)]
    pub volume_mute: bool,
    #[serde(default)]
    pub source: Option<Route>,
    #[serde(default = "clocks_default")]
    pub clocks: bool,
    #[serde(default)]
    pub mirror_icons: bool,
}
fn clocks_default() -> bool {
    true
}
impl Prepare {
    pub fn input_options(&self) -> crate::activation::Options {
        crate::activation::Options {
            calendar: self.custom_calendar,
            volume_scroll: self.volume_scroll,
            volume_mute: self.volume_mute,
        }
    }
    pub fn plan(&self) -> Result<Plan, String> {
        if self.version != VERSION || self.routes.is_empty() {
            return Err("任务栏准备请求无效".into());
        }
        self.owner.validate()?;
        self.layout.validate()?;
        if let Some(adaptive) = &self.adaptive {
            adaptive.validate()?;
        }
        let mut routes = self.routes.clone();
        if let Some(source) = &self.source {
            if source.secondary || !self.mirror_icons {
                return Err("托盘来源配置无效".into());
            }
            if let Some(existing) = routes.iter().find(|r| r.window == source.window) {
                if existing != source {
                    return Err("托盘来源与目标身份冲突".into());
                }
            } else {
                routes.push(source.clone());
            }
        }
        let mut plan = Plan::build(
            &routes,
            &self
                .routes
                .iter()
                .map(|r| r.device.clone())
                .collect::<Vec<_>>(),
            Options {
                clocks: self.clocks,
                tray: self.mirror_icons,
                icons: true,
                control_center: self.mirror_icons,
                copied_taskbars_only: true,
            },
        )?;
        for target in &mut plan.targets {
            if !target.models.is_empty() {
                target.models.push(crate::topology::Role::ShowDesktop);
            }
        }
        if plan.targets.is_empty() {
            return Err("所选范围没有可启用的组件".into());
        }
        Ok(plan)
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.is_empty() || bytes.len() > MAX_REQUEST {
            return Err("任务栏准备请求尺寸无效".into());
        }
        let request: Self = serde_json::from_slice(bytes).map_err(|_| "任务栏准备请求格式无效")?;
        request.plan()?;
        Ok(request)
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reply {
    pub version: u32,
    pub owner: Owner,
    pub endpoint: u64,
    pub targets: Vec<(u64, u64)>,
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<Enabled>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Enabled {
    pub clocks: Vec<u64>,
    pub tray: bool,
    pub input: bool,
    pub notices: Vec<String>,
}
impl Reply {
    pub fn validate(&self, request: &Prepare) -> Result<(), String> {
        if self.version != VERSION || self.owner != request.owner {
            return Err("任务栏准备响应身份不匹配".into());
        }
        if let Some(error) = &self.error {
            if self.endpoint != 0
                || !self.targets.is_empty()
                || error.len() > 4096
                || self.enabled.is_some()
            {
                return Err("任务栏错误响应无效".into());
            }
            return Err(error.clone());
        }
        let clocks = request
            .plan()?
            .targets
            .iter()
            .filter(|t| t.clock)
            .map(|t| t.route.window)
            .collect::<Vec<_>>();
        let active = if let Some(enabled) = &self.enabled {
            if enabled.clocks.len() > clocks.len()
                || enabled.clocks.iter().enumerate().any(|(i, window)| {
                    !clocks.contains(window) || enabled.clocks[..i].contains(window)
                })
                || enabled.tray && !request.mirror_icons
                || enabled.input
                    && !(request.custom_calendar || request.volume_scroll || request.volume_mute)
                || enabled.input && enabled.clocks.is_empty()
                || enabled.notices.len() > 64
                || enabled.notices.iter().any(|n| n.len() > 2048)
                || enabled.clocks.is_empty() && !enabled.tray
            {
                return Err("任务栏实际启用能力超出请求或为空".into());
            }
            &enabled.clocks
        } else {
            &clocks
        };
        if self.endpoint == 0 || self.targets.len() != active.len() {
            return Err("任务栏响应缺少目标或端点".into());
        }
        if !active.is_empty() {
            crate::activation::Gate::new(self.owner.clone(), self.targets.clone())?;
        }
        if self
            .targets
            .iter()
            .any(|(clock, _)| !active.contains(clock))
        {
            return Err("任务栏响应含未请求的时钟".into());
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn request() -> Prepare {
        Prepare {
            version: VERSION,
            owner: Owner {
                nonce: 7,
                process_id: 2,
                receiver: 3,
            },
            layout: crate::tests::layout(),
            adaptive: None,
            routes: vec![Route {
                window: 11,
                process_id: 12,
                thread_id: 13,
                secondary: false,
                device: "DISPLAY1".into(),
            }],
            custom_calendar: true,
            volume_scroll: false,
            volume_mute: false,
            clocks: true,
            mirror_icons: false,
            source: None,
        }
    }
    #[test]
    fn tray_source_is_read_only_and_only_requested_clock_targets_are_returned() {
        let mut r = request();
        let primary = r.routes[0].clone();
        r.routes[0].window = 25;
        r.routes[0].device = "DISPLAY2".into();
        r.routes[0].secondary = true;
        r.source = Some(primary.clone());
        r.mirror_icons = true;
        let plan = r.plan().unwrap();
        assert_eq!(plan.source, Some(primary));
        assert_eq!(plan.targets.len(), 1);
        assert_eq!(
            plan.targets[0].models,
            [
                crate::topology::Role::HiddenIcons,
                crate::topology::Role::NotificationIcons,
                crate::topology::Role::SystemIcons,
                crate::topology::Role::PrivacyIndicators,
                crate::topology::Role::ControlCenter,
                crate::topology::Role::ShowDesktop,
            ]
        );
        let reply = Reply {
            version: VERSION,
            owner: r.owner.clone(),
            endpoint: 100,
            targets: vec![(25, 50)],
            error: None,
            enabled: None,
        };
        reply.validate(&r).unwrap();
        r.clocks = false;
        assert!(reply.validate(&r).is_err());
        Reply {
            targets: vec![],
            ..reply
        }
        .validate(&r)
        .unwrap();
        r.source.as_mut().unwrap().thread_id += 1;
        assert!(r.plan().is_err());
    }
    #[test]
    fn preparation_is_bounded_and_rejects_ambiguous_or_cross_thread_targets() {
        let mut request = request();
        let bytes = serde_json::to_vec(&request).unwrap();
        let decoded = Prepare::decode(&bytes).unwrap();
        let plan = decoded.plan().unwrap();
        assert!(
            plan.source.is_none() && plan.targets[0].clock && plan.targets[0].models.is_empty()
        );
        request.routes.push(request.routes[0].clone());
        assert!(request.plan().is_err());
        request.routes[1].window = 14;
        request.routes[1].device = "DISPLAY2".into();
        request.routes[1].thread_id = 15;
        assert!(request.plan().is_err());
        request.routes.clear();
        assert!(request.plan().is_err());
        assert!(Prepare::decode(&vec![0; MAX_REQUEST + 1]).is_err());
        let mut value = serde_json::from_slice::<serde_json::Value>(&bytes).unwrap();
        value["frame"] = serde_json::json!({"top":"unexpected activation"});
        assert!(Prepare::decode(&serde_json::to_vec(&value).unwrap()).is_err());
    }
    #[test]
    fn reply_must_identify_exact_owner_endpoint_and_target_set() {
        let request = request();
        let reply = Reply {
            version: VERSION,
            owner: request.owner.clone(),
            endpoint: 21,
            targets: vec![(11, 22)],
            error: None,
            enabled: None,
        };
        reply.validate(&request).unwrap();
        let mut wrong = reply.clone();
        wrong.owner.nonce += 1;
        assert!(wrong.validate(&request).is_err());
        let mut wrong = reply.clone();
        wrong.targets = vec![(99, 22)];
        assert!(wrong.validate(&request).is_err());
        let mut wrong = reply.clone();
        wrong.endpoint = 0;
        assert!(wrong.validate(&request).is_err());
        let mut wrong = reply.clone();
        wrong.targets.push((11, 22));
        assert!(wrong.validate(&request).is_err());
        let wrong = Reply {
            error: Some("capture failed".into()),
            endpoint: 0,
            targets: vec![],
            ..reply
        };
        assert_eq!(wrong.validate(&request).unwrap_err(), "capture failed");
    }
    #[test]
    fn partial_reply_keeps_only_requested_successful_capabilities() {
        let mut request = request();
        request.routes.push(Route {
            window: 19,
            secondary: true,
            device: "DISPLAY2".into(),
            ..request.routes[0].clone()
        });
        let mut reply = Reply {
            version: VERSION,
            owner: request.owner.clone(),
            endpoint: 21,
            targets: vec![(11, 22)],
            error: None,
            enabled: Some(Enabled {
                clocks: vec![11],
                tray: false,
                input: false,
                notices: vec!["DISPLAY2 unavailable".into()],
            }),
        };
        reply.validate(&request).unwrap();
        reply.enabled.as_mut().unwrap().clocks.push(19);
        assert!(reply.validate(&request).is_err());
        reply.enabled.as_mut().unwrap().clocks = vec![99];
        assert!(reply.validate(&request).is_err());
        reply.enabled.as_mut().unwrap().clocks = vec![11];
        reply.enabled.as_mut().unwrap().tray = true;
        assert!(reply.validate(&request).is_err());
    }
}
