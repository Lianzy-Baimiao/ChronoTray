[CmdletBinding()]
param(
    [string]$PythonPath = 'python',
    [string]$OutputDirectory,
    [switch]$SkipDependencyInstall
)
$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path $PSScriptRoot -Parent
$sourceDirectory = Join-Path $PSScriptRoot 'compatibility'
$buildDirectory = Join-Path $projectRoot 'build\compatibility-helper'
$venvDirectory = Join-Path $buildDirectory 'venv'
$pythonExecutable = Join-Path $venvDirectory 'Scripts\python.exe'
$output = if ($OutputDirectory) {
    $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
} else {
    Join-Path $projectRoot 'target\release'
}
[IO.Directory]::CreateDirectory($buildDirectory) | Out-Null
[IO.Directory]::CreateDirectory($output) | Out-Null
if (-not (Test-Path -LiteralPath $pythonExecutable)) {
    & $PythonPath -m venv $venvDirectory
    if ($LASTEXITCODE -ne 0) { throw 'Cannot create the compatibility helper build environment.' }
}
if (-not $SkipDependencyInstall) {
    & $pythonExecutable -m pip install --disable-pip-version-check -r (Join-Path $sourceDirectory 'requirements-build.txt')
    if ($LASTEXITCODE -ne 0) { throw 'Cannot install the pinned compatibility helper build dependencies.' }
}
$manifest = Join-Path $buildDirectory 'compatibility-helper.json'
$identityScript = 'import json,pathlib,sys; sys.path.insert(0,sys.argv[1]); from runtime_probe import helper_identity; pathlib.Path(sys.argv[2]).write_text(json.dumps(helper_identity()),encoding="utf-8")'
# Windows PowerShell 5.1 strips embedded quotes in native command arguments.
$identityScript | & $pythonExecutable - $sourceDirectory $manifest
if ($LASTEXITCODE -ne 0) { throw 'Cannot calculate the compatibility helper source identity.' }
$arguments = @(
    '-m', 'PyInstaller', '--noconfirm', '--clean', '--onefile', '--console',
    '--name', 'ChronoTray.Compatibility', '--distpath', $output,
    '--workpath', (Join-Path $buildDirectory 'pyinstaller'), '--specpath', $buildDirectory,
    '--add-data', ($manifest + ';.'), '--collect-all', 'capstone', '--hidden-import', 'pefile',
    (Join-Path $sourceDirectory 'runtime_probe.py')
)
$previousPath = $env:PATH
$basePython = & $pythonExecutable -c 'import sys; print(sys.base_prefix)'
try {
    # Resolve runtime DLLs from this Python installation and Windows. A host
    # application's PATH can otherwise add unrelated copies to the bundle.
    $env:PATH = @((Split-Path $pythonExecutable -Parent), $basePython, (Join-Path $basePython 'DLLs'), (Join-Path $env:SystemRoot 'System32'), $env:SystemRoot) -join ';'
    & $pythonExecutable @arguments
} finally {
    $env:PATH = $previousPath
}
if ($LASTEXITCODE -ne 0) { throw 'Compatibility helper packaging failed.' }
$executable = Join-Path $output 'ChronoTray.Compatibility.exe'
if (-not (Test-Path -LiteralPath $executable)) { throw 'Compatibility helper executable was not produced.' }
$licenseDirectory = Join-Path $output 'Compatibility-Licenses'
$licenseScript = @'
import importlib.metadata as metadata
import json
from pathlib import Path
import shutil
import sys
import urllib.request

destination = Path(sys.argv[1])
destination.mkdir(parents=True, exist_ok=True)
python_license = Path(sys.base_prefix) / "LICENSE.txt"
if not python_license.is_file():
    raise RuntimeError("Python runtime license is missing")
shutil.copyfile(python_license, destination / "Python-LICENSE.txt")
dependency_licenses = Path(sys.base_prefix) / "Doc/html/license.html"
if dependency_licenses.is_file():
    shutil.copyfile(dependency_licenses, destination / "Python-dependency-licenses.html")
else:
    version = str(sys.version_info.major) + "." + str(sys.version_info.minor)
    with urllib.request.urlopen("https://docs.python.org/" + version + "/license.html", timeout=45) as response:
        data = response.read(2 * 1024 * 1024)
    if b'OpenSSL' not in data or b'Apache License' not in data:
        raise RuntimeError("Python dependency license page is incomplete")
    (destination / "Python-dependency-licenses.html").write_bytes(data)
components = {"Python": sys.version.split()[0]}
for name in ("capstone", "pefile", "pyinstaller", "pyinstaller-hooks-contrib"):
    package = metadata.distribution(name)
    files = [file for file in package.files or []
             if Path(file).name.lower().startswith(("license", "copying", "notice"))]
    if not files:
        raise RuntimeError("Missing license for " + name)
    for index, file in enumerate(files):
        shutil.copyfile(package.locate_file(file), destination / (name + "-" + str(index) + "-" + Path(file).name))
    components[name] = package.version
(destination / "components.json").write_text(json.dumps(components, indent=2) + "\n", encoding="utf-8")
'@
$licenseScript | & $pythonExecutable - $licenseDirectory
if ($LASTEXITCODE -ne 0) { throw 'Cannot collect the bundled compatibility helper licenses.' }
[pscustomobject]@{
    Executable = $executable
    SHA256 = (Get-FileHash -LiteralPath $executable -Algorithm SHA256).Hash.ToLowerInvariant()
    Source = (Get-Content -LiteralPath $manifest -Raw | ConvertFrom-Json).source_sha256
    Licenses = $licenseDirectory
    SizeMiB = [math]::Round((Get-Item -LiteralPath $executable).Length / 1MB, 2)
}
