; Build with tools/Build-Setup.ps1. Payload directories are immutable so an
; Explorer-loaded DLL from the previous build cannot block an upgrade.
#ifndef PayloadDir
  #error PayloadDir must point to a verified portable package
#endif
#ifndef AppVersion
  #error AppVersion is required
#endif
#ifndef BuildId
  #error BuildId is required
#endif
#define AppExe "{app}\versions\" + BuildId + "\ChronoTray.exe"

[Setup]
AppId={{5E194991-FAEA-4BD7-BE88-D7B6B639EA3E}
AppName={cm:ProductName}
AppVersion={#AppVersion}
AppVerName={cm:ProductName} {#AppVersion}
AppPublisher=Lianzy-Baimiao
AppPublisherURL=https://github.com/Lianzy-Baimiao/ChronoTray
AppSupportURL=https://github.com/Lianzy-Baimiao/ChronoTray/issues
VersionInfoVersion={#AppVersion}.0
VersionInfoDescription=ChronoTray · 托盘日历 安装程序
DefaultDirName={localappdata}\Programs\ChronoTray
DefaultGroupName=ChronoTray
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
MinVersion=10.0.19044
WizardStyle=modern dynamic
WizardSizePercent=110
SetupIconFile=..\assets\litetray.ico
UninstallDisplayIcon={#AppExe}
UninstallDisplayName={cm:ProductName} {#AppVersion}
OutputDir=..\dist
OutputBaseFilename=ChronoTray-{#AppVersion}-Setup-x64
Compression=lzma2
SolidCompression=yes
CloseApplications=no
RestartApplications=no
SetupLogging=yes
UsePreviousAppDir=yes
UsePreviousGroup=no
DisableDirPage=auto
ShowLanguageDialog=no

[Languages]
Name: "zhcn"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"
Name: "en"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
; The content hash in BuildId covers the application, DLLs and analyser. Check the actual
; file bytes on reinstall, so intact, loaded DLLs never need overwriting.
Source: "{#PayloadDir}\ChronoTray.exe"; DestDir: "{app}\versions\{#BuildId}"; Flags: ignoreversion; Check: NeedsBinary('ChronoTray.exe', '{#ExeHash}')
Source: "{#PayloadDir}\litetray_taskbar_adapter.dll"; DestDir: "{app}\versions\{#BuildId}"; Flags: ignoreversion; Check: NeedsBinary('litetray_taskbar_adapter.dll', '{#AdapterHash}')
Source: "{#PayloadDir}\ChronoTray.Compatibility.exe"; DestDir: "{app}\versions\{#BuildId}"; Flags: ignoreversion; Check: NeedsBinary('ChronoTray.Compatibility.exe', '{#HelperHash}')
; Pre-stage immutable paths so a read-only installation needs no DLL writes.
Source: "{#PayloadDir}\litetray_taskbar_adapter.{#AdapterHash}.dll"; DestDir: "{app}\versions\{#BuildId}"; Flags: ignoreversion; Check: NeedsImmutableBinary('litetray_taskbar_adapter.{#AdapterHash}.dll', '{#AdapterHash}')
Source: "{#PayloadDir}\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#PayloadDir}\README.zh-CN.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#PayloadDir}\CHANGELOG.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#PayloadDir}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#PayloadDir}\NOTICE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#PayloadDir}\THIRD-PARTY-NOTICES.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#PayloadDir}\Compatibility-Licenses\*"; DestDir: "{app}\Compatibility-Licenses"; Flags: ignoreversion recursesubdirs
Source: "{#PayloadDir}\docs\*"; DestDir: "{app}\docs"; Flags: ignoreversion recursesubdirs
Source: "{#PayloadDir}\crates\*"; DestDir: "{app}\crates"; Flags: ignoreversion recursesubdirs
Source: "{#PayloadDir}\data\*"; DestDir: "{app}\data"; Flags: ignoreversion recursesubdirs

[InstallDelete]
Type: files; Name: "{userprograms}\LiteTray\LiteTray.lnk"; Check: HasLegacyInstallation
Type: files; Name: "{userprograms}\LiteTray\{cm:UninstallProgram,LiteTray}.lnk"; Check: HasLegacyInstallation
Type: dirifempty; Name: "{userprograms}\LiteTray"; Check: HasLegacyInstallation
Type: files; Name: "{autodesktop}\LiteTray.lnk"; Tasks: desktopicon; Check: HasLegacyInstallation

[Icons]
Name: "{group}\ChronoTray"; Filename: "{#AppExe}"; Parameters: "--settings"; WorkingDir: "{app}\versions\{#BuildId}"
Name: "{group}\{cm:UninstallProgram,ChronoTray}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\ChronoTray"; Filename: "{#AppExe}"; Parameters: "--settings"; WorkingDir: "{app}\versions\{#BuildId}"; Tasks: desktopicon

[Run]
Filename: "{#AppExe}"; Parameters: "--settings"; Description: "{cm:LaunchProgram,ChronoTray}"; Flags: nowait postinstall skipifsilent

[CustomMessages]
zhcn.ProductName=ChronoTray · 托盘日历
en.ProductName=ChronoTray
zhcn.CloseFailed=ChronoTray 未能正常退出。请从 ChronoTray 托盘菜单退出后重试，安装程序不会强制结束 Explorer。
en.CloseFailed=ChronoTray could not exit normally. Exit it from its tray menu and retry. Setup will not terminate Explorer.
zhcn.StartupFailed=无法更新 ChronoTray 的登录启动项。请检查 Windows 任务计划程序服务和当前用户权限。
en.StartupFailed=Could not update ChronoTray logon settings. Check the Windows Task Scheduler service and current user permissions.

[Code]
var
  StoppedExe: String;
  Installed: Boolean;

function GetWindowThreadProcessId(Window: HWND; var ProcessId: Cardinal): Cardinal;
  external 'GetWindowThreadProcessId@user32.dll stdcall';
function OpenProcess(Access: Cardinal; Inherit: Boolean; ProcessId: Cardinal): THandle;
  external 'OpenProcess@kernel32.dll stdcall';
function CloseHandle(Handle: THandle): Boolean;
  external 'CloseHandle@kernel32.dll stdcall';
function QueryFullProcessImageName(Process: THandle; Flags: Cardinal; Name: String; var Size: Cardinal): Boolean;
  external 'QueryFullProcessImageNameW@kernel32.dll stdcall';
function WaitForSingleObject(Handle: THandle; Milliseconds: Cardinal): Cardinal;
  external 'WaitForSingleObject@kernel32.dll stdcall';

function HasLegacyInstallation: Boolean;
var
  Entry: TFindRec;
  Versions: String;
begin
  Result := False;
  Versions := ExpandConstant('{app}\versions\');
  if FindFirst(Versions + '*', Entry) then begin
    try
      repeat
        if (Entry.Name <> '.') and (Entry.Name <> '..') and
           FileExists(Versions + Entry.Name + '\LiteTray.exe') then begin
          Result := True;
          Break;
        end;
      until not FindNext(Entry);
    finally
      FindClose(Entry);
    end;
  end;
end;

function NeedsBinary(Name, ExpectedHash: String): Boolean;
var
  Path: String;
begin
  Path := ExpandConstant('{app}\versions\{#BuildId}\') + Name;
  Result := True;
  if FileExists(Path) then
    Result := CompareText(GetSHA256OfFile(Path), ExpectedHash) <> 0;
end;

function NeedsImmutableBinary(Name, ExpectedHash: String): Boolean;
var
  Path: String;
begin
  Path := ExpandConstant('{app}\versions\{#BuildId}\') + Name;
  if DirExists(Path) then
    RaiseException('Content-named DLL path is a directory: ' + Path);
  Result := not FileExists(Path);
  if (not Result) and (CompareText(GetSHA256OfFile(Path), ExpectedHash) <> 0) then
    RaiseException('Content-named DLL is damaged and will not be overwritten: ' + Path);
end;

function StopHost(OnlyInstalled: Boolean): Boolean;
var
  Window: HWND;
  ProcessId, Size, Attempts: Cardinal;
  Process: THandle;
  Path: String;
begin
  Result := True;
  Window := FindWindowByClassName('LiteTray.Settings.1');
  if Window = 0 then Exit;
  GetWindowThreadProcessId(Window, ProcessId);
  Process := OpenProcess($00101000, False, ProcessId); { SYNCHRONIZE | QUERY_LIMITED_INFORMATION }
  if Process = 0 then begin
    Result := False;
    Exit;
  end;
  try
    Size := 32768;
    SetLength(Path, Size);
    if not QueryFullProcessImageName(Process, 0, Path, Size) then begin
      Result := False;
      Exit;
    end;
    SetLength(Path, Size);
    if (CompareText(ExtractFileName(Path), 'ChronoTray.exe') <> 0) and
       (CompareText(ExtractFileName(Path), 'LiteTray.exe') <> 0) then begin
      Result := False;
      Exit;
    end;
    if OnlyInstalled and (Pos(Lowercase(AddBackslash(ExpandConstant('{app}'))), Lowercase(Path)) <> 1) then Exit;
    Log('Requesting normal ChronoTray exit: ' + Path);
    PostMessage(Window, $0111, 33, 0); { WM_COMMAND / EXIT: restores owned taskbar state }
    Result := False;
    for Attempts := 1 to 160 do begin
      if WaitForSingleObject(Process, 0) = 0 then begin
        Result := True;
        if not OnlyInstalled then StoppedExe := Path;
        Break;
      end;
      Sleep(50);
    end;
  finally
    CloseHandle(Process);
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  if not StopHost(False) then Result := CustomMessage('CloseFailed')
  else Result := '';
end;

procedure UpdateStartup(Argument: String);
var
  ResultCode: Integer;
  Host: String;
begin
  Host := ExpandConstant('{#AppExe}');
  if not Exec(Host, Argument, ExtractFileDir(Host), SW_HIDE, ewWaitUntilTerminated, ResultCode) or (ResultCode <> 0) then begin
    Log(Argument + ' failed: ' + IntToStr(ResultCode));
    SuppressibleMsgBox(CustomMessage('StartupFailed'), mbError, MB_OK, IDOK);
  end;
end;

procedure CurStepChanged(Step: TSetupStep);
begin
  if Step = ssPostInstall then begin
    UpdateStartup('--upgrade-startup');
    Installed := True;
  end;
end;

procedure DeinitializeSetup;
var
  ResultCode: Integer;
begin
  { A cancelled or failed install must not leave the previous host stopped. }
  if (not Installed) and (StoppedExe <> '') and FileExists(StoppedExe) then
    Exec(StoppedExe, '--background', ExtractFileDir(StoppedExe), SW_HIDE, ewNoWait, ResultCode);
end;

function InitializeUninstall: Boolean;
begin
  Result := StopHost(True);
  if not Result then SuppressibleMsgBox(CustomMessage('CloseFailed'), mbError, MB_OK, IDOK);
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
begin
  if Step = usUninstall then UpdateStartup('--uninstall-startup');
  { Never delete %LOCALAPPDATA%\LiteTray or credentials: these are user data. }
end;
