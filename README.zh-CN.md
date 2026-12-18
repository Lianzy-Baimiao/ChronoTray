# LiteTray · 轻托盘

[English](README.md) · **简体中文**

在每块屏幕上查看时间、天气和托盘图标。单击任务栏时钟，打开日历和今天的安排。

[**下载 Windows x64 版**](https://github.com/Lianzy-Baimiao/LiteTray/releases/latest) · [更新记录](CHANGELOG.md) · [使用指南](docs/usage.md)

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

- **时钟 → 交互与多屏**　选择显示时钟的屏幕，单独开启副屏托盘复制。时钟支持自定义双行内容、字体、颜色和天气。
- **界面 → 时间弹层**　选择左右或上下布局，拖动排列月历、天气、农历信息、日程与待办、往年今日和黄历宜忌。
- **界面 → 外观**　选择普通或代码风格，搭配墨蓝、雾紫或暖炭。边角可选圆角或直角，导航可放在左侧或顶部。
- **今日**　在日历里添加待办、日程、生日、纪念日和倒数日，设置闹钟，或开始番茄钟和倒计时。
- **偏好 → 云同步**　可选 HTTPS WebDAV 目录或 GitHub、Gitee 私有仓库。自行选择同步事项和设置，首次同步合并事项，已有的云端设置优先。[配置说明](docs/usage.md)

## 安装与兼容性

支持 Windows 11 x64。下载 `LiteTray-<版本>-Setup-x64.exe` 为当前用户安装，或解压 `LiteTray-<版本>-windows-x64.zip` 直接运行。配置和日程保存在 `%LOCALAPPDATA%\LiteTray`。

Windows 11 21H2 仅支持主屏时钟。首次自动适配需要联网下载微软符号文件。可在 **偏好 → 兼容性** 查看本机支持的功能。[兼容性说明](docs/compatibility.md)

> [!WARNING]
> **开发版存在兼容性风险。** 时钟和托盘复制会向资源管理器加载适配器，调用未公开的 Windows 接口。适配器出错可能导致资源管理器重启，任务栏和桌面短暂消失。退出 LiteTray 后，适配器会在资源管理器下次重启时卸载。

---

[反馈问题](https://github.com/Lianzy-Baimiao/LiteTray/issues) · [构建状态](https://github.com/Lianzy-Baimiao/LiteTray/actions/workflows/ci.yml) · [Apache 2.0](LICENSE) · [第三方声明](THIRD-PARTY-NOTICES.md) · [爱发电](https://ifdian.net/a/lianzy)
