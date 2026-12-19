# ChronoTray · 托盘日历

[![Bilibili](https://img.shields.io/badge/-Bilibili-FB7299?style=flat-square&logo=bilibili&logoColor=white)](https://space.bilibili.com/231697508)
[![Afdian](https://img.shields.io/badge/-Afdian-946CE6?style=flat-square&logo=afdian&logoColor=white)](https://ifdian.net/a/lianzy)

**English** · [简体中文](README.zh-CN.md)

ChronoTray is an open-source Windows 11 taskbar calendar. Customize the Windows 11 clock and mirror tray icons across monitors. Click the clock to see your calendar, weather and plans for the day.

[**Download for Windows x64**](https://github.com/Lianzy-Baimiao/ChronoTray/releases/latest) · [Changelog](CHANGELOG.md) · [User guide](docs/usage.md)

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/taskbar-en-dark.png">
    <img width="700" alt="Taskbar with tray icons, date, time with seconds and weather" src="docs/images/taskbar-en-light.png">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/flyout-side-en-dark.png">
    <img width="68.5%" alt="Standard style with the calendar and weather side by side" src="docs/images/flyout-side-en-light.png">
  </picture>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/flyout-stacked-en-dark.png">
    <img width="29.4%" alt="Code style with the calendar above the weather" src="docs/images/flyout-stacked-en-light.png">
  </picture>
</p>

## Customize your taskbar and clock flyout

- **Clock → Input & displays** lets you choose which monitors show the clock and enable tray mirroring separately. Customize both clock lines with your own format, fonts, colors and weather.
- **Design → Clock flyout** lets you switch between side-by-side and stacked layouts. Choose and reorder the calendar, weather, lunar date, agenda, historical events and Chinese almanac.
- **Design → Appearance** offers Standard and Code styles, nine preset palettes, custom foreground and background colors, rounded or square corners, and top or side navigation.
- **Reminders** brings together tasks, events, birthdays, anniversaries, countdowns, alarms and focus preferences. To start a Pomodoro session or countdown, click the taskbar clock and select **Timer**.
- **Settings → Cloud sync** syncs items and preferences across PCs using an HTTPS WebDAV folder or a private GitHub or Gitee repository. Choose what to sync, then test the connection. The first sync combines items and uses existing cloud settings.

## Installation and compatibility

On Windows 11 x64, run `ChronoTray-<version>-Setup-x64.exe` to install for your account, or extract `ChronoTray-<version>-windows-x64.zip` for portable use. Settings and schedules are stored in `%LOCALAPPDATA%\LiteTray`.

Windows 11 21H2 supports the primary clock only. Automatic setup needs internet access to download Microsoft symbols when a matching profile is missing. Check **Settings → Compatibility** for available features. [Compatibility notes](docs/compatibility.md)

> [!WARNING]
> The clock and tray features load an adapter into File Explorer that uses undocumented Windows interfaces. If the adapter fails, Explorer may restart and the desktop and taskbar may disappear briefly. The adapter stays loaded until Explorer restarts.

---

[Report an issue](https://github.com/Lianzy-Baimiao/ChronoTray/issues) · [Apache 2.0](LICENSE) · [Third-party notices](THIRD-PARTY-NOTICES.md)
