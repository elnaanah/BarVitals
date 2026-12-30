#Requires -Version 5.1
<#
.SYNOPSIS
    Cleanly removes BarVitals from startup, Start Menu, registry preferences, and %LOCALAPPDATA%\BarVitals.
#>
[CmdletBinding()]
param()

$ErrorActionPreference = 'SilentlyContinue'

Get-Process -Name BarVitals | Stop-Process -Force
Start-Sleep -Milliseconds 300

Remove-ItemProperty -Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name 'BarVitals'
Remove-Item -Path 'HKCU:\Software\BarVitals' -Recurse -Force

$lnkPath = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\BarVitals.lnk'
if (Test-Path $lnkPath) { Remove-Item $lnkPath -Force }

$installDir = Join-Path $env:LOCALAPPDATA 'BarVitals'
if (Test-Path $installDir) { Remove-Item $installDir -Recurse -Force }

Write-Host 'BarVitals has been completely removed.' -ForegroundColor Yellow
