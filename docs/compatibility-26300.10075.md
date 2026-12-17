# Windows 11 26300.10075 兼容性

作者 lianzy

## 2026-12-03 自动适配与双屏验证

普通启动已支持在内置识别不足时调用随包自动分析助手。当前系统的宿主、XAML source
与 SystemTray.dll 托盘入口分别通过静态分析，适配器再次校验当前加载的映像与真实控件。
验证时设置 `LITETRAY_COMPATIBILITY_MODE=adaptive` 绕过内置记录，空适配缓存下正常
后台启动成功，主副屏原位置都读回自定义日期、秒数、天气、体感和湿度。

副屏为 150% DPI。验收使用物理坐标，两个时钟均位于各自任务栏范围内。副屏应用图标
数量与主屏一致，退出后恢复原有图标数量、系统时间、尺寸和可见性。Explorer 的进程、
线程和窗口身份保持一致。原始记录位于本轮工作目录的
`work/native-clock/adaptive-release-cold-verified/acceptance.json`。

独立实机命令还通过主屏 240→320 宽度更新，以及副屏六次文字刷新、自动宽度伸缩、
应用图标复制、仅托盘模式和停止恢复。报告为 `adaptive-final-width.json` 与
`adaptive-secondary-tray-final.json`。日历点击、滚轮、菜单及悬停的完整交互矩阵仍需
单独验证，后续 Windows 的新接口契约仍可能需要补充分析实现。

完整串行回归为 430 通过、14 忽略，界面性能维持原阈值。协议实验特性 84 项、Python
100 项、磁盘后台检查、fmt、Clippy 和三项发布检查均通过。

一次较早的运行态只读检查未收到响应，后续多轮缓存与空缓存验收未再复现。新增诊断
保留响应格式错误及发送结果，超大报告会返回带原会话身份的精简错误，后到的无效
响应也无法覆盖已验证成功的响应。该改动改善可诊断性，原偶发失败原因尚未确认。

后续跨进程实验复现了另一条具体失败路径。Windows 提前 ReplyMessage 时，原检查
发送会先于快照回传返回，宿主随即销毁接收窗口，回传以 Win32 1400 失败。宿主现在
在同一五秒预算内保留会话和窗口，等待通过身份检查的快照。四项真实窗口钩子回归
覆盖提前回复、无效后有效回复、没有快照与只有无效快照。历史 Explorer 故障是否由
同一触发源造成尚未确认。

首次真实联网还发现 HTTP 200 的 Taskbar.View PDB 正文只有 2,424,054 字节，响应和
MSF 头均声明 50,745,344 字节。下载器补充长度、范围、响应身份核验与有限续传，完整
接收后继续验证 GUID 和 DBI age。两份托盘符号的空缓存独立下载通过。四份符号全空
缓存的串行下载累计超过 240 秒，普通启动验收失败，随后改为最多四路并行准备镜像
和符号，DbgHelp 与 ABI 分析保持串行。最终完整启动的验收结果另行记录。

最终发布构建在 2026 年 12 月 3 日 11 时 32 分 29 秒从全空符号与适配缓存启动，
11 时 35 分 11 秒完成接管。四份符号均真实联网下载，时钟与托盘分析均为可用。
主副屏原位文字、天气、秒数推进、图标数量、连续 20 次检查和退出恢复全部通过。
原始记录为 `work/native-clock/adaptive-network-parallel-final/acceptance.json`，
全程保持同一 Explorer 进程与任务栏窗口，用户配置哈希一致。

最终工作区串行回归 434 通过、14 忽略，协议实验特性 84 项、Python 108 项及单独的
后台磁盘检查通过。fmt、Clippy、发布构建与三项发布脚本通过。

安装构建 `5.17.3-7251a63362e0` 已完成六个程序文件、七份依赖许可证、快捷方式与
开机启动项核验。安装版强制自动路径通过双屏原位显示、秒数推进、每屏四个应用图标、
连续 20 次检查与退出恢复。正常环境启动通过相同原位显示与连续 10 次检查后留在后台。
安装前后用户配置校验值一致。
安装验收记录为 `work/native-clock/adaptive-installed-final/acceptance.json` 与
`work/native-clock/adaptive-installed-running-final/acceptance.json`。

## 2026-12-02 的原位时钟修复

26300.10075 的时钟 profile 已进入默认目录，使用
`system_tray_frame_in_taskbar_repeater_v1` 拓扑。修复后的 lab 构建已在本机单屏上完成
任务栏原位置的文字、宽度更新和停止恢复。正式构建随后通过保存配置下的普通启动、秒数刷新及正常退出恢复检查。

本次故障来自系统托盘框架的父子路径变化。旧遍历跳过 `TaskbarFrameRepeater`，旧发现逻辑
只接受根节点的直接子框架，因此无法到达新位置的时钟。实机树显示的路径如下。

```text
TaskbarFrame [Taskbar.TaskbarFrame]
  RootGrid [Windows.UI.Xaml.Controls.Grid]
    TaskbarFrameRepeater [Microsoft.UI.Xaml.Controls.ItemsRepeater]
      "" [Taskbar.TaskbarExtensionElement]
        "" [Windows.UI.Xaml.Controls.ContentPresenter]
          "" [SystemTray.SystemTrayFrame]
            SystemTrayFrameGrid [Windows.UI.Xaml.Controls.StackPanel]
```

该树仍使用 Windows.UI.Xaml 和 WinUI 2.9。新拓扑逐层匹配观察到的名称、类型及唯一直接
子节点，发现后的对象身份、线程、父级和 XamlRoot 检查继续执行。宿主与 source 偏移保持
原有独立核验结果。

本日上一轮交付启用了任务栏上方的独立时钟，用户反馈任务栏原位置仍是系统时钟。
本轮按上述实际 XAML 路径完成原位时钟适配。

## 原位时钟实测

原始记录为 `work/native-clock/fixed-live.json`。
运行时间为北京时间 2026 年 12 月 2 日 23 时 47 分 33 秒至 23 时 47 分 49 秒，
`scope` 为 `primary_clock_live`，`monitor_count` 为 1，结果为 `passed=true`、
`status=completed`。

| 检查 | 观察结果 |
| --- | --- |
| 原位文字更新 | 依次读回 `LT LIVE 01 · Sandbox check A`、`LT LIVE 02 · Sandbox check B`、`LT LIVE 03 · Sandbox check C` |
| 时钟容器宽度 | 29 → 240 → 320 → 320 → 29 |
| 停止恢复 | 时间恢复为 `23:47`、日期恢复为空字符串，宽度、高度及可见性恢复 |
| Explorer 连续性 | 前后 PID 均为 16880，任务栏 TID 均为 18688，HWND 均为 131756 |
| 清理 | `cleanup_acknowledged=true`、`explorer_identity_preserved=true` |

系统原日期控件处于隐藏状态，因此组合文字在上行读回，日期字段也分别写入了 A、B、C。
更新样本间隔为 1100 毫秒，报告没有独立计数 Shell 的刷新回调。该 probe 未导出字体、
颜色、tooltip 数值或原始绑定，也未注入点击、滚轮等输入。

## 正式构建与安装复验

正式构建使用默认特性。串行工作区测试为 413 通过、0 失败、14 忽略，单独执行的后台兼容检查通过。
协议实验注册表 73 项、Python 工具 82 项通过，fmt、clippy、release 构建及 FaultBeacon、
磁盘兼容导出、隔离 XAML 检查均通过。首次工作区运行有一项设置页冷启动耗时为 113 毫秒，
单独复测为 51 毫秒，随后完整串行复测通过，阈值保持原值。

普通入口使用用户配置与天气缓存的副本。23 时 58 分的两次原生 `TimeInnerTextBlock` 读回如下。

```text
2026/12/02 星期三  23:58:14
晴间多云 23°C · 体感 25°C · 湿度 80%

2026/12/02 星期三  23:58:16
晴间多云 23°C · 体感 25°C · 湿度 80%
```

该文字可见，高度为 30.48 像素，位于原任务栏区域内。独立时钟窗口数量为零，Explorer
身份保持一致，配置文件 SHA-256 与原始用户配置一致。通过正常退出命令后，原生时间、
宽度和可见性恢复。完整结果保存在本轮工作目录的 `work/native-clock/release-startup-3/acceptance.json`。

| 正式二进制 | SHA-256 |
| --- | --- |
| LiteTray.exe | `eec62af68d1263b347f7d6b649a6bb4239597d71c2101fda2f74b53ee755d9cb` |
| litetray_taskbar_adapter.dll | `cfda148f0620be259deba0f27681f409820103049e76b2c201bed82b371cb303` |
| litetray_popup_hook.dll | `f26cb629d003e7fcb7fa2c706bdc0702aa03dae37b7bb2572d80994a20f2104c` |

安装构建为 `5.17.3-701fccb3a537`，安装器返回 0。五个已安装程序文件与上表及对应内容哈希
文件一致。桌面和开始菜单快捷方式、开机启动项均指向该构建。用户配置校验值保持不变。
安装版原位读回的秒数从 `00:01:40` 到 `00:01:42`，第二行包含天气、体感和湿度，
独立时钟窗口数量为零。随后用安装版再次完成正常退出恢复检查。原始记录位于本轮工作目录
`work/native-clock/installed-startup/acceptance.json`、`installed-exit/acceptance.json`
及 `installation-verification.json`。

## 2026-12-01 的原生任务栏实验档案

12 月 1 日的静态采集阶段产出候选证据和仅时钟的实验档案。当时尚未进行实机验收，
档案只在显式 `--features compatibility-lab` 构建中注册。后续 lab 运行出现的框架查找失败
已在 12 月 2 日定位到上述重复器路径。以下保留静态阶段的采集范围和模块证据。

## 采集范围

| 项 | 值 |
| --- | --- |
| 采集时间 | `2026-12-01T03:36:47Z` |
| 系统根 | `C:\Windows`（本机安装，x86_64 采集器） |
| 工具 | `tools/compatibility/inspect_modules.py` |
| 原始证据 | `local/compat-26300.10075-r2/`（本地分析输入，不入库） |
| `scope.disk_only` | `true` |
| `explorer_accessed` / `target_dlls_loaded` | `false` / `false` |
| `runtime_topology_checked` | `false` |
| `coherent_installation_verified` | `false` |
| `registry_modified` | `false` |
| 顶层 `analysis_blockers` | 空 |
| `production_ready` | `false` |

`candidate.json` 的 `label` 是 `Windows 11 Pro 26H2 26300.10075 (local)`，且
`label_used_for_matching: false`。市场版本名不参与任何匹配，所以档案的 `system_label`
只写内部版本号，不声明 26H2。

采集前先用 5.17.3 对本机做过磁盘核对（`local/compat-installed-5.17.3.json`）：三个模块
全部为 `unknown_image`，`profile_id: null`，即 5.17.3 对该系统既不识别时钟也不识别托盘。

## 模块身份

| 角色 | 文件 | SHA-256 | timestamp | image_size | pdb_age |
| --- | --- | --- | --- | --- | --- |
| taskbar | `System32/taskbar.dll` | `8018ecdb…dd5f5b` | 1047610018 | 3276800 | 1 |
| shell | `System32/twinui.pcshell.dll` | `468fa6e9…1c6dba` | 1177605949 | 10395648 | 1 |
| tray | `SystemApps/MicrosoftWindows.Client.Core_cw5n1h2txyewy/SystemTray.dll` | `a4db88ea…0e07ed` | 1792800938 | 2113536 | 1 |

托盘模块身份已记录，但**档案中没有托盘字段**，原因见下文。

PDB 来自 Microsoft 公共符号服务器，经 GUID 与 DBI age 校验后才进入缓存，
DbgHelp 用独立 non-invading 会话加 `SYMOPT_EXACT_SYMBOLS` 复核：

| 角色 | PDB SHA-256 | 字节 | info_age / dbi_age | pdb/dbg unmatched | 枚举符号 |
| --- | --- | --- | --- | --- | --- |
| taskbar | `53f24459…` | 7614464 | 3 / 1 | false / false | 2046 |
| shell | `222a1d77…` | 33648640 | 3 / 1 | false / false | 1643 |
| tray | `e8c8919d…` | 11137024 | 2 / 1 | false / false | 1121 |

## 宿主符号（taskbar.dll，六个角色齐全）

| 角色 | RVA | 节起点 / 大小 | 可执行 |
| --- | --- | --- | --- |
| `primary_site` | 1911848 = `0x1D2C28` | `0x1C8000` / `0x882FA` | 否 |
| `secondary_site` | 1926704 = `0x1D6630` | `0x1C8000` / `0x882FA` | 否 |
| `primary_host` | 1188528 = `0x1222B0` | `0x1000` / `0x1C569A` | 是 |
| `secondary_host` | 1515280 = `0x171F10` | `0x1000` / `0x1C569A` | 是 |
| `frame_height` | 704948 = `0xAC1B4` | `0x1000` / `0x1C569A` | 是 |
| `release_host` | 229744 = `0x38170` | `0x1000` / `0x1C569A` | 是 |

四个可执行角色各自保留 16 字节 prologue，并落在 `.pdata` 边界内；两个 site 角色是数据，
prologue 为空。`element_offset` = 16（`0x10`）。`HasFocus@TaskbarHost` 位于
`0x138F0C`，作为宿主锚点一并核对。

## source 链（twinui.pcshell.dll）

| 项 | 值 |
| --- | --- |
| recipe | `xaml_explorer_host_child_v1` |
| `host_child_offset` | 56（`0x38`） |
| `child_source_offset` | 16（`0x10`） |
| `child_vtable_rva` | 7973176 = `0x79A938` |
| `factory_vtable_rva` | 8104952 = `0x7BABF8` |
| ABI getter（child vtable slot 8） | `0x52C10` |
| 实现 getter（该 getter 的唯一直接调用） | `0x52C68` |
| factory create（factory vtable slot 6） | `0x163B60` |
| `abi_this_adjustment` | −16 |
| `implementation_source_field` | 32（`0x20`） |
| 寄存器形态 | `rdi_content_helper_v1` |

三个符号都是装饰名直接绑定（`uses_raw_alias: false`），各自带独立锚点，没有使用模糊
名回退。结构与已验收的 26300.9818 同族：recipe、`element_offset`、`host_child_offset`
和 `child_source_offset` 完全一致，只有地址不同。**同族不等于继承验收**。

静态阶段从字符串推断 topology 线索为 `system_tray_frame_v1`。托盘模块按 UTF-16LE 包含
`SystemTray.SystemTrayFrame`、`SystemTrayFrameGrid`、`TimeInnerTextBlock`、
`DateInnerTextBlock`、`NotificationAreaIcons`、`SecondaryClockStack`。
12 月 2 日的实机 XAML 树补足了父子路径证据，当前 topology 已改为
`system_tray_frame_in_taskbar_repeater_v1`，线程、HWND 和 XamlRoot 归属仍由运行时核验。

## 12 月 1 日静态阶段的托盘 screen_rect 审核

该次采集解析了托盘的两个通用坐标成员。`GetInvocationPointRelativeToScreen` 位于 `0xB8F70`、
`GetIconBoundsRelativeToScreen` 位于 `0xB8E44`，两者都是 `rsi_input_rbx_result_v1`。
当时第三个入口 `screen_rect` 的两个候选函数均记录为 `unreviewed`。

| 候选 | 位置 | ABI 候选 | 阻塞原因（原文） |
| --- | --- | --- | --- |
| `GetScreenRectFromXamlElement` | `0xB904C` | `system_tray_coordinates_x64_v1` | `Expected one reviewed instruction sequence, got 0: (('mov', 'r15, r8'), ('mov', 'rsi, rdx'), ('mov', 'r14, rcx'))`；另有 `Borrowed ScreenRect changed instruction 0` |
| `DragDropManager::ScreenRectForElement` | `0xA9304` | `system_tray_drag_drop_borrowed_coordinates_x64_v1` | `Missing/ambiguous complete borrowed ScreenRect recipe: 0 matches, 104 instructions` |

该次记录的 `geometry_capabilities` 为 `notification_area_bounds: unavailable`、
`drag_drop_hit_testing: unreviewed`、`copilot_button_geometry: unavailable`；
`implementation_selection` 为 `requires_consumer_choice`，顶层 `abi_candidate` 为 `null`，
`entries` 只有两项。

采集发现函数体内部寄存器分配发生变化。传值入口改为
`mov r12, r8` / `mov r14, rdx` / `mov r15, rcx`，共 113 条指令，当时模板期望的三条
搬运序列一次都没出现。装饰签名与 9818 相同
（`?GetScreenRectFromXamlElement@@YA?AUtagRECT@@UFrameworkElement@Xaml@UI@Windows@winrt@@PEAUHWND__@@@Z`），
调用约定为 RCX 结果、RDX 按值 element、R8 HWND。该次审核待补的内容是 113 条指令的
静态校验模板（TransformToVisual / TransformBounds 被调者、
GetDpiForWindow / MulDiv / MapWindowPoints 导入槽、六次 MulDiv 与两次累加、
`lea r9d,[r13-0x5e]` 的 count=2，以及 `[rbp-0x60]`、`[rbp-0x50]` 和入参三处释放的空值守卫），
以及相应离线拒绝测试。这些条目描述 12 月 1 日证据的状态。

`Profile::validate()` 要求托盘模块、ABI、用途和三个入口要么齐全要么全缺，部分证据会被
显式拒绝。所以本档案按 21H2 `windows11-22000.318-x64-clock` 的先例整块省略托盘字段。

## 档案内容与注册位置

当前档案位于
`crates/adapter-protocol/profiles/windows11-26300.10075-x64-clock.json`。

- `id` = `windows11-26300.10075-x64-clock`，`system_label` = `Windows 11 26300.10075 x64 - clock-only`
- 只有 `taskbar`、`shell`、`host`、`source`、`topology`
- `topology` = `system_tray_frame_in_taskbar_repeater_v1`
- 无 `tray` / `tray_abi` / `tray_geometry` / `tray_entries`，也无 `notification_area`
- 原 taskbar、shell、host、source 字段由 `local/make-10075-clock-profile.py` 从
  `candidate.json` 机械转写，保留了 RVA、prologue 和 PDB GUID。topology 本轮根据实机路径修正。

默认的 `profiles/execution-fingerprints.json` 包含 taskbar、shell 两条
`fingerprint: null` + `unavailable_reason`，这两个模块继续使用精确映像身份匹配。

`support_profile()` 按档案形态派生说明文字，无托盘且无通知区独立宿主时输出
"这份适配资料提供时钟功能，尚未包含托盘复制"。内嵌验收目录按显式记录生成，
该 profile 的七个场景目前仍为 `not_run`，本次独立现场结果记录在上文。
`new_profiles_and_replaced_images_do_not_inherit_recorded_acceptance` 继续检查新 profile
和替换映像的验收隔离。

## 验证记录（2026-12-01）

| 命令 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check` | 通过 |
| `cargo test -p litetray-adapter-protocol --locked --features compatibility-lab -- --test-threads=1` | 70 通过 / 0 失败 |
| `cargo test -p litetray-adapter-protocol`（默认特性） | 69 通过 / 0 失败 |
| `cargo test --workspace --all-targets --locked -- --test-threads=1` | 92 通过 / 1 失败 |
| `cargo test -p litetray --features compatibility-lab --bin LiteTray -- --test-threads=1` | 92 通过 / 1 失败 |
| `cargo clippy -p litetray-adapter-protocol --all-targets --locked --features compatibility-lab -- -D warnings` | 通过 |
| `python -m unittest discover -s tools/compatibility -p 'test_*.py'` | 72 通过 |

两处失败均与本改动无关，已在干净的 `604e47e` 基线上复现同样结果：
`ui::visual_checks::english_pages_and_timer_tabs_fit_native_controls`（英文"Calendar &
weather"按钮文字 134×20 超出可用 132×34）；`cargo clippy --workspace` 另有 3 处
`nonminimal_bool`（`crates/taskbar-adapter/src/tray_menu_transfer_checks.rs:51` 及
`litetray` lib 两处），基线相同，来自本机较新的 clippy。

新增 `clock_only_lab_candidate_claims_no_tray_evidence`：核对档案可解码、托盘四项全空、
`tray_evidence()` 为 `None`、两个模块哈希与 `host.module` 身份一致、现代 recipe 与工厂虚表
存在；并验证只加 `tray_abi` 会被 `tray_evidence()` 和 `validate()` 同时拒绝、
变更后的 taskbar 身份不会命中该档案。

## 12 月 1 日实验档案的验证边界

下列限制仅描述当时的内置档案。12 月 3 日的双屏、混合 DPI 和托盘复制结果见本文开头。

- Explorer 重启和长时间运行未在本轮验证。
- 日历点击、菜单、悬停、滚轮音量及中键静音未在此次原位时钟 probe 中验证。
- 当前 profile 仅提供时钟，托盘复制、通知区域坐标和拖放命中尚未通过本机实测。
- 副屏、多屏变化、混合 DPI、ARM64 不在本轮范围。
- 活动会话仍须检查加载映像身份、代码、所有权、线程和 XamlRoot。
