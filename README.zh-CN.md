# ChronoTray · 托盘日历

[![哔哩哔哩](https://img.shields.io/badge/-%E5%93%94%E5%93%A9%E5%93%94%E5%93%A9-FB7299?style=flat-square&logo=bilibili&logoColor=white)](https://space.bilibili.com/231697508)
[![爱发电](https://img.shields.io/badge/-%E7%88%B1%E5%8F%91%E7%94%B5-946CE6?style=flat-square&logo=afdian&logoColor=white)](https://ifdian.net/a/lianzy)

[English](README.md) · **简体中文**

ChronoTray（托盘日历）是一款开源的 Windows 任务栏日历，采用原生 Rust 与 Win32 编写。自定义时钟，单击即可查看日历、天气和今天的安排；默认开启关闭设置页释放缓存后，双屏后台常驻平均仅占约 **1–2 MB** 内存（空载可低至 ~0.9 MB），打开设置窗口或弹层时临时占用最高约 **10 MB**，关闭后自动回落（任务管理器专用工作集口径）。

[**下载 Windows x64 版**](https://github.com/Lianzy-Baimiao/ChronoTray/releases/latest) · [更新记录](CHANGELOG.md) · [使用指南](docs/usage.md)

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/taskbar-zh-dark.png">
    <img width="700" alt="任务栏预览，包含托盘图标、日期、秒钟与天气" src="docs/images/taskbar-zh-light.png">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/flyout-side-zh-dark.png">
    <img width="68.5%" alt="普通风格，月历和天气左右排列" src="docs/images/flyout-side-zh-light.png">
  </picture>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/flyout-stacked-zh-dark.png">
    <img width="29.4%" alt="代码风格，月历和天气上下排列" src="docs/images/flyout-stacked-zh-light.png">
  </picture>
</p>

## 自定义任务栏和时间弹层

- **时钟 → 交互与多屏**　选择显示时钟的屏幕。时钟支持自定义双行内容、字体、颜色和天气。Windows 10 经典任务栏和已适配的 Windows 11 版本支持单独开启副屏托盘复制。
- **界面 → 时间弹层**　选择左右或上下布局，拖动排列月历、天气、农历信息、日程与待办、往年今日和黄历宜忌。
- **界面 → 外观**　选择普通或代码风格，搭配九种预设配色，也可自定义前景色和背景色。边角可选圆角或直角，导航可放在左侧或顶部。
- **提醒**　管理待办、日程、生日、纪念日和倒数日，设置闹钟和专注时长。点击任务栏时间，在弹出面板顶部选择 **计时器**，即可使用番茄钟和倒计时。
- **偏好 → 云同步**　可选 HTTPS WebDAV 目录或 GitHub、Gitee 私有仓库。自行选择同步事项和设置，首次同步合并事项，已有的云端设置优先。[配置说明](docs/usage.md)

## 安装与兼容性

**Windows 11 x64**　下载 `ChronoTray-<版本>-Setup-x64.exe` 为当前用户安装，或解压 `ChronoTray-<版本>-windows-x64.zip` 直接运行。配置和日程保存在 `%LOCALAPPDATA%\LiteTray`。

**Windows 10 x64（全版本经典任务栏，已在 21H2 / 22H2 实测）及 Windows 11 ExplorerPatcher / StartAllBack 经典任务栏**　运行 `ChronoTray-<版本>-Setup-x64.exe`（v5.27.0 及以上支持 StartAllBack，v5.26.0 及以上支持 Windows 10 与 ExplorerPatcher）即可使用经典任务栏支持。水平任务栏支持自动或自定义时钟宽度，副屏可复制主屏可见托盘图标和隐藏图标入口（使用 StartAllBack 时保留其自带副屏托盘）。请先打开系统时钟。

Windows 11 21H2 仅支持主屏时钟。Windows 11 缺少匹配的适配资料时，自动适配需要联网下载微软符号文件。可在 **偏好 → 兼容性** 查看本机支持的功能。[兼容性说明](docs/compatibility.md)

> [!WARNING]
> 在 Windows 10 和 11 上，时钟和托盘复制会向资源管理器加载适配器，调用未公开的 Windows 接口。适配器出错可能导致资源管理器重启，任务栏和桌面短暂消失。退出 ChronoTray 后，适配器会在资源管理器下次重启时卸载。

---

[反馈问题](https://github.com/Lianzy-Baimiao/ChronoTray/issues) · [Apache 2.0](LICENSE) · [第三方声明](THIRD-PARTY-NOTICES.md)
