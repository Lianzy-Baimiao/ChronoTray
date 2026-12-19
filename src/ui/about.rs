//! Native links on the About page. Project icons are local EXE resources.
use super::*;

struct Link {
    id: u16,
    label: &'static str,
    url: &'static str,
    visual: Visual,
}

enum Visual {
    Badge(icons::Icon, u32, u32),
    Project(u16, &'static str),
}

const BADGES: [Link; 2] = [
    Link {
        id: 610,
        label: "哔哩哔哩",
        url: "https://space.bilibili.com/231697508",
        visual: Visual::Badge(icons::Icon::Bilibili, rgb(174, 38, 89), rgb(255, 148, 185)),
    },
    Link {
        id: 611,
        label: "爱发电",
        url: "https://ifdian.net/a/lianzy",
        visual: Visual::Badge(icons::Icon::Afdian, rgb(102, 53, 182), rgb(196, 163, 255)),
    },
];
const PROJECTS: [Link; 3] = [
    Link {
        id: 612,
        label: "FluentCal",
        url: "https://github.com/Lianzy-Baimiao/FluentCal",
        visual: Visual::Project(2, "桌面日历与甘特图"),
    },
    Link {
        id: 613,
        label: "LiteView",
        url: "https://github.com/Lianzy-Baimiao/LiteView",
        visual: Visual::Project(3, "轻量看图与编辑"),
    },
    Link {
        id: 614,
        label: "AirPlay3",
        url: "https://github.com/Lianzy-Baimiao/AirPlay3",
        visual: Visual::Project(4, "经典音乐播放器"),
    },
];

fn link(id: u16) -> Option<&'static Link> {
    BADGES.iter().chain(&PROJECTS).find(|item| item.id == id)
}

pub(super) fn destination(id: u16) -> Option<&'static str> {
    link(id).map(|item| item.url)
}

impl App {
    pub(super) unsafe fn about_settings(&mut self, c: &Config, width: i32) {
        unsafe {
            let (x, w) = settings::content_column(width, 736);
            let icon = self.control("STATIC", "", 0, SS_ICON as u32, x, 105, 64, 64);
            SendMessageW(
                icon,
                STM_SETICON,
                app_icon::load(interface::layout_dpi(self.dpi) * 2, true) as usize,
                0,
            );
            let name = self.label("ChronoTray · 托盘日历", x + 80, 106, w - 370, 32);
            SendMessageW(name, WM_SETFONT, self.title_font as usize, 0);
            self.caption(
                &format!("{UI_REVISION}  ·  Lianzy-Baimiao"),
                x + 80,
                142,
                w - 370,
                26,
            );
            self.button("项目主页", 607, x + w - 268, 120, 128);
            self.button("查看版本", OPEN_RELEASE, x + w - 128, 120, 128);
            self.divider(x, 200, w);

            self.section("应用更新", x, 226, w - 200);
            self.button("检查更新", UPDATE, x + w - 172, 221, 172);
            self.check("启动时检查更新", c.updates.check_on_startup, 603, x, 270, w);
            self.check("接收预览版本", c.updates.include_prerelease, 602, x, 310, w);
            let status = self.control(
                "STATIC",
                &self.update_message(),
                608,
                SS_LEFT as u32,
                x,
                352,
                w,
                52,
            );
            SetPropW(status, wide("LiteTray.Muted").as_ptr(), 1usize as HANDLE);
            self.divider(x, 409, w);

            self.section("作者的其他项目", x, 440, w - 248);
            self.button(BADGES[0].label, BADGES[0].id, x + w - 232, 433, 118);
            self.button(BADGES[1].label, BADGES[1].id, x + w - 104, 433, 104);
            for (i, project) in PROJECTS.iter().enumerate() {
                let left = (w + 14) * i as i32 / 3;
                let right = (w + 14) * (i as i32 + 1) / 3 - 14;
                self.control(
                    "BUTTON",
                    project.label,
                    project.id,
                    WS_TABSTOP | BS_OWNERDRAW as u32,
                    x + left,
                    489,
                    right - left,
                    136,
                );
            }
        }
    }
}

pub(super) unsafe fn draw_link(
    item: &DRAWITEMSTRUCT,
    t: design::Theme,
    dark: bool,
    hover: bool,
    focus: bool,
) -> bool {
    let Some(link) = link(item.CtlID as u16) else {
        return false;
    };
    unsafe {
        let r = item.rcItem;
        let dc = item.hDC;
        let dpi = interface::layout_dpi(GetDpiForWindow(item.hwndItem).max(96)) as i32;
        let s = |n: i32| n * dpi / 96;
        let pressed = item.itemState & ODS_SELECTED != 0;
        let active = pressed || hover;
        let font = SendMessageW(item.hwndItem, WM_GETFONT, 0, 0) as HFONT;
        let flags = DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS;
        match link.visual {
            Visual::Badge(icon, light_ink, dark_ink) => {
                let ink = if t.high_contrast {
                    t.text
                } else if dark {
                    dark_ink
                } else {
                    light_ink
                };
                let fill = if t.high_contrast {
                    t.control
                } else {
                    design::blend(t.surface, ink, if active { 18 } else { 9 })
                };
                let edge = if focus || t.high_contrast {
                    ink
                } else {
                    design::blend(fill, ink, 18)
                };
                design::button_surface(dc, r, fill, edge, s(34), pressed);
                icons::draw(dc, icon, design::rect(s(14), s(7), s(20), s(20)), ink, fill);
                design::text(
                    dc,
                    tr(link.label),
                    RECT { left: s(42), ..r },
                    font,
                    ink,
                    flags,
                );
            }
            Visual::Project(resource, description) => {
                let fill = if active { t.tint } else { t.field };
                let edge = if focus || active { t.accent } else { t.border };
                design::button_surface(dc, r, fill, edge, s(18), pressed);
                let side = s(40);
                let icon = LoadImageW(
                    GetModuleHandleW(null()),
                    resource as *const u16,
                    IMAGE_ICON,
                    side,
                    side,
                    LR_SHARED,
                );
                DrawIconEx(dc, s(17), s(16), icon, side, side, 0, null_mut(), DI_NORMAL);
                icons::draw(
                    dc,
                    icons::Icon::Detach,
                    design::rect(r.right - s(34), s(18), s(16), s(16)),
                    if active { t.accent } else { t.muted },
                    fill,
                );
                let name = make_font(s(16), 600, &design::font_face());
                let line = |top| design::rect(s(18), s(top), r.right - s(36), s(24));
                design::text(dc, link.label, line(68), name, t.text, flags);
                DeleteObject(name);
                design::text(dc, tr(description), line(95), font, t.muted, flags);
            }
        }
        if focus {
            let mut ring = r;
            InflateRect(&mut ring, -s(4), -s(4));
            DrawFocusRect(dc, &ring);
        }
    }
    true
}
