# ChronoTray · 托盘日历

[![Bilibili](https://img.shields.io/badge/-Bilibili-FB7299?style=flat-square&logo=bilibili&logoColor=white)](https://space.bilibili.com/231697508)
[![Afdian](https://img.shields.io/badge/-Afdian-946CE6?style=flat-square&logo=afdian&logoColor=white)](https://ifdian.net/a/lianzy)

**English** · [简体中文](README.zh-CN.md)

ChronoTray is an open-source taskbar calendar for Windows, built with native Rust and Win32. Customize the clock and click it to see your calendar, weather and plans for the day. With settings-page cache release enabled by default, background usage on dual monitors averages around **1–2 MB** (down to ~0.9 MB when idle), rising temporarily up to ~**10 MB** while the settings window or flyouts are open and dropping back after they close (Task Manager private working set).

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

- **Clock → Input & displays** lets you choose which monitors show the clock. Customize both lines with your own format, fonts, colors and weather. You can enable tray mirroring independently on the Windows 10 classic taskbar and compatible Windows 11 builds.
- **Design → Clock flyout** lets you switch between side-by-side and stacked layouts. Choose and reorder the calendar, weather, lunar date, agenda, historical events and Chinese almanac.
- **Design → Appearance** offers Standard and Code styles, nine preset palettes, custom foreground and background colors, rounded or square corners, and top or side navigation.
- **Reminders** brings together tasks, events, birthdays, anniversaries, countdowns, alarms and focus preferences. To start a Pomodoro session or countdown, click the taskbar clock and select **Timer**.
- **Settings → Cloud sync** syncs items and preferences across PCs using an HTTPS WebDAV folder or a private GitHub or Gitee repository. Choose what to sync, then test the connection. The first sync combines items and uses existing cloud settings.

## Installation and compatibility

**Windows 11 x64** · Run `ChronoTray-<version>-Setup-x64.exe` to install for your account, or extract `ChronoTray-<version>-windows-x64.zip` for portable use. Settings and schedules are stored in `%LOCALAPPDATA%\LiteTray`.

**Windows 10 x64 (classic taskbar, tested on 21H2 / 22H2) & Windows 11 with ExplorerPatcher / StartAllBack** · Run `ChronoTray-<version>-Setup-x64.exe` (v5.27.0+ for StartAllBack, v5.26.0+ for Windows 10 & ExplorerPatcher) for classic taskbar support. Keep the system clock enabled. Horizontal taskbars support automatic and custom clock widths. Secondary taskbars can mirror visible notification icons and the hidden icons button (or keep StartAllBack's built-in secondary tray).

Windows 11 21H2 supports the primary clock only. On Windows 11, automatic setup downloads Microsoft symbols when a matching profile is missing. Check **Settings → Compatibility** for available features. [Compatibility notes](docs/compatibility.md)

> [!WARNING]
> On Windows 10 and 11, the clock and tray features load an adapter into File Explorer that uses undocumented Windows interfaces. If the adapter fails, Explorer may restart and the desktop and taskbar may disappear briefly. The adapter stays loaded until Explorer restarts.

---

[Report an issue](https://github.com/Lianzy-Baimiao/ChronoTray/issues) · [Apache 2.0](LICENSE) · [Third-party notices](THIRD-PARTY-NOTICES.md)
