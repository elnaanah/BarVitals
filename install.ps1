<#
.SYNOPSIS
    Builds (or copies a prebuilt) BarVitals binary, installs it to %LOCALAPPDATA%\BarVitals,
    creates a Start Menu shortcut, enables Windows auto-start, and launches it.
#>
[CmdletBinding()]
param(
    [switch]$NoAutoStart,
    [string]$PrebuiltExe
)

$ErrorActionPreference = "Stop"
$installDir = Join-Path $env:LOCALAPPDATA "BarVitals"
$targetExe  = Join-Path $installDir "BarVitals.exe"

# Stop running instance if present
Get-Process BarVitals -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 300

New-Item -ItemType Directory -Path $installDir -Force | Out-Null

if ($PrebuiltExe -and (Test-Path $PrebuiltExe)) {
    Copy-Item $PrebuiltExe $targetExe -Force
} else {
    & (Join-Path $PSScriptRoot "build.ps1") -OutDir $installDir
}

# Create Start Menu shortcut
$startMenu = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\BarVitals.lnk"
$wsh = New-Object -ComObject WScript.Shell
$lnk = $wsh.CreateShortcut($startMenu)
$lnk.TargetPath = $targetExe
$lnk.WorkingDirectory = $installDir
$lnk.IconLocation = "$targetExe,0"
$lnk.Description = "BarVitals - Native Windows 11 Taskbar System Monitor"
$lnk.Save()

# Configure per-user auto-start (no admin required)
$runKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
if (-not $NoAutoStart) {
    Set-ItemProperty -Path $runKey -Name "BarVitals" -Value "`"$targetExe`""
}

Start-Process -FilePath $targetExe
Write-Host "Installed and launched BarVitals at $targetExe" -ForegroundColor Green
