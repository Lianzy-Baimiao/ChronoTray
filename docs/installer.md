# Windows 安装包

作者 lianzy

`dist/ChronoTray-<版本>-Setup-x64.exe` 为 ChronoTray 的 x64 安装程序，当前源码支持 Windows 10 21H2（19044）及以上版本，文件名包含软件名、版本和架构。默认简体中文，并根据系统语言支持英文；有程序图标、开始菜单入口、可选桌面快捷方式和 Windows“已安装的应用”卸载入口。

默认安装根目录为 `%LOCALAPPDATA%\Programs\ChronoTray`，不请求管理员权限。从 5.18.0 起，主程序、自动适配助手 `ChronoTray.Compatibility.exe` 和两份配套 DLL 放入 `versions/<版本>-<内容摘要>/`。四个文件共同决定摘要，以免升级时覆盖 Explorer 仍在使用的 DLL。重装会逐文件核对 SHA-256，内容一致的文件不覆盖。助手的运行时和依赖许可位于安装根目录的 `Compatibility-Licenses`。

每份 DLL 同时带有 `<原文件名>.<完整 SHA256>.dll` 内容命名副本，宿主只从校验通过的副本加载。它与 `ChronoTray.exe` 保持同目录；固定名称 DLL 用来确定当前版本的内容。新旧内容使用不同加载路径，避免原路径文件被改名替换后 Windows 仍返回旧映像。安装包预先包含副本，所以只读安装目录也能运行；开发构建缺少副本时会在同目录原子创建，已有内容文件绝不覆盖。删除旧副本前应等待相应宿主进程退出，不能通过修改或替换内容命名文件来更新。

安装前通过 `WM_COMMAND/EXIT` 请求已运行的 ChronoTray 正常退出，并等待最多八秒；失败则停止安装，不强制终止进程。取消或失败时尝试后台恢复刚退出的旧实例。安装成功后，原有开机启动项改为安装目录中的新路径；未启用开机启动的用户不会被自动启用。普通向导完成页选择启动程序后会打开设置首页，可直接启用任务栏时钟；开机启动仍在后台运行，静默安装不自动运行程序。

开机启动使用当前用户的登录计划任务 `LiteTray-<用户 SID>`，以普通权限在交互会话运行 `ChronoTray.exe --background`，触发器无额外延时。升级时，安装程序将已有任务指向新版本。旧版的 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 中的 `LiteTray` 启动项会在任务注册成功后移除。启用自启的主实例会在正常启动和保存设置时修复登记路径。隔离数据目录跳过启动时的自动修复。

登录后若任务栏尚未创建，ChronoTray 会等待 Explorer 就绪并重试。助手程序、相关系统模块和所需托盘功能匹配时，完整有效的兼容结果可跨登录复用。关闭自启会清理当前用户对应的任务和旧启动项。

卸载只退出安装目录内的 ChronoTray，并仅删除仍指向该安装根目录的开机启动项。用户配置、日程、天气缓存和凭据保留。安装程序不结束 Explorer 或 Windhawk；任务栏接管仍受当前 Windows 版本和其他托盘修改工具的兼容性检查约束。

## 构建

```powershell
.\tools\Build-Setup.ps1
.\tools\Build-Setup.ps1 -SkipBuild -BinaryPath <完整发布目录>\ChronoTray.exe
```

脚本通过 Cargo 元数据读取根包版本；设置页、更新检测、HTTP 标识及 EXE 文件资源也使用这一版本。打包时先核对 EXE 的产品版本和文件版本，拒绝将旧程序装进新版本安装包，包括使用 `-SkipBuild` 时。脚本打包宿主、适配 DLL、图标资源、产品说明及第三方声明。Inno Setup 可通过 `-CompilerPath` 指定，输出目录可通过 `-OutputDirectory` 指定。以 5.27.0 为例，默认产物：

- `dist/ChronoTray-5.27.0-Setup-x64.exe`
- `dist/ChronoTray-5.27.0-Setup-x64.exe.sha256`：校验内容使用对应的完整安装包文件名。
- `dist/ChronoTray-5.27.0-Setup-x64.manifest.json`：版本、安装包文件名、二进制摘要和安装后的相对 EXE 路径。

GitHub Releases 使用相同的命名规则。不同版本可同时保存在下载目录中，不会混成多个 `Setup.exe`。

## 5.9.1 验证

使用实际 Setup 在不切换的非输入桌面执行安装和卸载，安装目录包含中文，结果均为退出码 0。已验证正常退出旧宿主的窗口协议、开始菜单快捷方式指向、三份二进制哈希、文件只读占用情况下重装、安装版首开、卸载记录清理，以及用户配置与日程哈希不变。测试的临时开机启动路径已恢复，当前开发实例保持运行。

本地证据：`local/setup591-check.json`、其中记录的安装／重装／卸载日志目录、`local/hidden-startup-packages/5.9.1-installed.json`。安装器编译器为 Inno Setup 7.1.0。
