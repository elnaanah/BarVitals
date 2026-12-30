#Requires -Version 5.1
<#
.SYNOPSIS
    Builds and installs BarVitals to %LOCALAPPDATA%\BarVitals, adds Start Menu shortcut, enables auto-start, and launches it.
#>
[CmdletBinding()]
param(
    [switch]$NoAutoStart
)

$ErrorActionPreference = 'Stop'

$installDir = Join-Path $env:LOCALAPPDATA 'BarVitals'
New-Item -ItemType Directory -Force -Path $installDir | Out-Null

# Keep source and build script alongside the binary for easy local rebuilds
Copy-Item (Join-Path $PSScriptRoot 'src\BarVitals.cs') (Join-Path $installDir 'BarVitals.cs') -Force

& (Join-Path $PSScriptRoot 'build.ps1') -OutDir $installDir

$exePath = Join-Path $installDir 'BarVitals.exe'

# Create Start Menu shortcut
$startMenuDir = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'
$lnkPath = Join-Path $startMenuDir 'BarVitals.lnk'
$ws = New-Object -ComObject WScript.Shell
$sc = $ws.CreateShortcut($lnkPath)
$sc.TargetPath = $exePath
$sc.WorkingDirectory = $installDir
$sc.Description = 'Native lightweight Windows 11 taskbar system monitor'
$sc.Save()

# Register per-user auto-start (no UAC required)
if (-not $NoAutoStart) {
    $runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
    New-ItemProperty -Path $runKey -Name 'BarVitals' -Value "`"$exePath`"" -PropertyType String -Force | Out-Null
}

Start-Process $exePath
Write-Host "Installed and launched BarVitals from $installDir" -ForegroundColor Green
