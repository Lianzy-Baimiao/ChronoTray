# LiteTray

> [!WARNING]
> **Development build with serious compatibility problems, being worked on.** The taskbar clock and tray mirroring load an adapter into the File Explorer process and call undocumented Shell interfaces. When the adapter fails, File Explorer crashes and restarts, and the taskbar and desktop disappear for a moment. Another program's installer telling Explorer to refresh its icons can also trigger this. After you quit LiteTray, the adapter stays in Explorer until Explorer restarts. Do not use it on a computer that needs to stay stable. See [Current limitations](#current-limitations).

[![Windows CI](https://github.com/Lianzy-Baimiao/LiteTray/actions/workflows/ci.yml/badge.svg)](https://github.com/Lianzy-Baimiao/LiteTray/actions/workflows/ci.yml)
[![Download](https://img.shields.io/github/v/release/Lianzy-Baimiao/LiteTray?include_prereleases&label=download)](https://github.com/Lianzy-Baimiao/LiteTray/releases)
[![Apache 2.0](https://img.shields.io/badge/License-Apache%202.0-blue)](LICENSE)
[![Support on Afdian](https://img.shields.io/badge/Support-Afdian-946ce6)](https://ifdian.net/a/lianzy)

[简体中文](README.md) · **English**

A useful clock, tray and calendar on every monitor. A native Windows desktop app built with Rust, with customizable taskbar clocks, mirrored tray icons, weather and local schedules.

![5.12.0 live secondary taskbar with mirrored icons and a two-line custom clock](docs/images/taskbar-5.12.0.png)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/calendar-5.19.0-en-dark.png">
  <img alt="5.19.0 calendar with lunar dates, festivals, hourly weather and schedules" src="docs/images/calendar-5.19.0-en-light.png">
</picture>

The taskbar is a live secondary-monitor capture of 5.12.0 (2026-11-08) using the user's Chinese clock template. The calendar is rendered by the native controls of 5.19.0 with sample weather and schedule data; lunar text and sample entry titles retain their original language. Images follow the page's light or dark theme.

## Download

[**Download the Windows x64 installer**](https://github.com/Lianzy-Baimiao/LiteTray/releases/latest) · [Changelog](CHANGELOG.md)

Download `LiteTray-<version>-Setup-x64.exe` from Releases, or the portable `LiteTray-<version>-windows-x64.zip`. The installer works per user and needs no administrator privileges. Settings, schedules and weather cache live in `%LOCALAPPDATA%\LiteTray`; upgrades and uninstall preserve user data. The installer is not digitally signed.

## Compatibility

LiteTray supports Windows 11 x64. ARM64 is unsupported. Version 5.19.0 includes ten built-in module profiles and can analyse other builds automatically. The table lists the scenarios tested on each build.

| Windows 11 | Build | Scenarios actually tested | Record (Chinese) |
| --- | --- | --- | --- |
| 21H2 | 22000.318 | Primary clock only: text, width, restoration. Both lines share the first line's style; secondary clocks and tray mirroring are unavailable | [21H2](docs/compatibility-21h2.md) |
| 22H2 / 23H2 | 22621.1702 / 22631.2861 | Primary-clock text and width updates, restoration, tray preparation and stop | [22H2 / 23H2](docs/compatibility-22h2-23h2.md) |
| 24H2 | 26100.1742 (Pro and Enterprise LTSC 2024) | Primary clock, tray preparation and stop; on Pro, also automatic recovery after a resolution change | [8037 / LTSC](docs/compatibility-next-versions.md) · [additional checks](docs/compatibility-completion-5.15.1.md) |
| 25H2 | 26200.8037 | Primary clock, tray preparation and stop; automatic recovery after a resolution change, a virtual `2 → 1 → 2` display cycle, and switching the second display between 100% and 125% scaling; primary-clock calendar clicks | [additional checks](docs/compatibility-completion-5.15.1.md) · [5.16.1](docs/compatibility-release-5.16.1.md) |
| 25H2 | 26200.8457 | Single display: primary-clock text and width updates, restoration, tray preparation and stop | [8457](docs/compatibility-8457.md) |
| 26H1 | 28000.1 | Single display: clock text updates, width changes and restoration, tray preparation and stop, primary-clock calendar clicks | [26H1](docs/compatibility-26h1.md) |
| 26H2 | 26300.9711 / 26300.9818 | 9818: single-display primary-clock text and width updates, restoration, tray preparation and stop; on a physical dual-monitor system with notifications present, clicks on both clocks, the notification bell, notification content and dismissal. 9711 has historical records only | [9818](docs/compatibility-9818.md) |
| 26H2 | 26300.10075 | Built-in primary clock. Automatic analysis enabled native clocks on both displays, seconds, weather, width changes, secondary tray mirroring and restoration on exit | [10075](docs/compatibility-26300.10075.md) |
| 26H2 | 26300.10253 | Automatic analysis. Both native taskbars showed the custom date, advancing seconds, weather and matching app icon counts | [10253](docs/compatibility.md#2630010253) |

The 9818 single-display checks ran in Windows Sandbox. The 9818 dual-monitor checks and the 10075 and 10253 checks ran on physical hardware. Other checks used independently installed virtual machines. Coverage of cumulative updates, real input, menus, mixed DPI and physical monitor hotplug remains incomplete. Build `28000.3365` of 26H1 remains experimental.

Host, XAML source and tray implementations are recognized separately. When built-in records cannot satisfy the selected features, the bundled analyser downloads matching Microsoft symbols and attempts to enable each verified capability. Module changes trigger fresh analysis, and temporary symbol failures are retried. Initial adaptation needs internet access. New interface contracts can require an implementation update. Clock settings show the running result, and **Settings → Compatibility** shows the file inspection. See the [automatic adaptation details, Chinese](docs/compatibility.md).

## Features

- **Taskbar clocks:** templates, individual weather fields, fonts, colors, alignment and presets. Width follows content; compact taskbars can use one or two lines.
- **Multiple monitors:** mirror the primary tray's icon order and visibility to secondary displays. Clock replacement and icon mirroring have separate switches.
- **Calendar and weather:** lunar dates, solar terms, popular festivals, Chinese public holidays and adjusted workdays; hourly forecasts, city search and approximate local location, with keyless weather providers. Detach and drag the calendar to keep it open.
- **Local schedules:** tasks, events, birthdays, anniversaries and countdowns, including editing directly in the calendar flyout.
- **Alarms and focus:** alarms, Pomodoro sessions, timers and optional sounds. Optional wheel volume control and middle-click mute over the taskbar clock.
- **Clock flyout** lets you show, hide and reorder the calendar, weather, lunar date, agenda, historical events and almanac.
- **Appearance** includes Standard and Code styles, three palettes, three window materials, rounded or square corners, and a choice of sidebar or top navigation.
- **Proxy:** weather, city search, holiday updates and update checks can follow the system proxy, connect directly, or use a manual HTTP / HTTPS / SOCKS5 proxy, with a connection test.
- **UI languages:** Simplified Chinese and English, following the Windows display language by default, with a manual choice in General. Lunar dates, almanac text and upstream holiday notices retain their original language.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/appearance-5.19.0-en-dark.png">
  <img alt="5.19.0 Appearance page with Standard and Code styles, palettes, corners, fonts and window materials" src="docs/images/appearance-5.19.0-en-light.png">
</picture>

The Appearance page in 5.19.0, rendered with native controls and sample data. [Clock flyout settings in Code style (dark)](docs/images/modules-5.19.0-en-dark.png) · [Light](docs/images/modules-5.19.0-en-light.png)

## Getting started

Enable the taskbar clock on **Today**. Use **Clock** to customize it or restore the system clock. Select **Input & displays** to configure clicks and choose monitors. Click the clock to open the flyout, then click again or click outside to dismiss it. Detach the flyout to keep it open. Closing settings keeps LiteTray running. Use the tray menu to exit.

In **Design → Clock flyout**, drag modules directly in the preview or use the handles and arrows in the list. Choose a side-by-side or stacked layout. Click the preview to see the result at full size.

In **Design → Appearance**, preview the style of the settings window and flyout. Select **Save settings** to keep your changes. Click the gear in the flyout to bring settings to the front. Open **About** to see the version and check for updates.

Open **Settings → Compatibility** to see this computer's check results and feature limitations, with shortcuts to clock and multi-monitor settings. Module information and earlier test records are under Diagnostic details. You can save a report and open its folder. Passing the initial check means a feature is ready to try; LiteTray checks the actual connection when you enable it.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/compatibility-5.19.0-en-dark.png">
  <img alt="5.19.0 Compatibility page, rendered by the native UI with sample check results" src="docs/images/compatibility-5.19.0-en-light.png">
</picture>

[Usage and development guide, Chinese](docs/usage.md) · [Installer guide, Chinese](docs/installer.md) · [Weather templates, Chinese](docs/weather-format.md) · [Proxy settings, Chinese](docs/proxy-settings-5.16.4.md)

[Compatibility checks and offline reports, Chinese](docs/compatibility.md) · [Windows 11 compatibility plan, Chinese](docs/windows11-compatibility-plan.md)

Choose **General → Language**, then save. Templates, entry titles and notes keep their original text. GitHub does not select a README based on your device language; use the language links at the top. [Language support](docs/languages.md)

## Current limitations

Taskbar integration uses an adapter inside Explorer and some undocumented Shell interfaces. Windows updates can affect compatibility, and adapter faults can affect Explorer.

The earlier report of a crash when clicking with Windows notifications present did not recur in 5.17.0 retesting on a dual-monitor 26300.9818 system (clock on both taskbars, notification bell, notification content and dismissal; toast banners were not covered).

A larger interface font size needs a larger settings window. Size 20 needs about 1513×1170 logical pixels, and the content does not fit on a display with a smaller work area.

See the [integration notes, Chinese](docs/taskbar-integration-and-store.md) and [Releases](https://github.com/Lianzy-Baimiao/LiteTray/releases) for other known limitations and validation details.

## Development and support

Development requires Rust stable, Windows C++ build tools and 64-bit Python. Build the bundled analyser with `tools/Build-CompatibilityHelper.ps1`. `tools/Build-Setup.ps1` runs the complete build. The installed application includes the Python runtime. This document is maintained by lianzy.

Licensed under the [Apache License 2.0](LICENSE). Third-party components retain their respective licenses.

[Report an issue](https://github.com/Lianzy-Baimiao/LiteTray/issues) · [Support on Afdian](https://ifdian.net/a/lianzy) · [License details](docs/licensing.md) · [Third-party notices](THIRD-PARTY-NOTICES.md)
