#Requires -Version 5.1
<#
.SYNOPSIS
    Builds BarVitals.exe using the built-in Windows .NET Framework 4.x C# compiler (zero SDK required).
#>
[CmdletBinding()]
param(
    [string]$OutDir = $PSScriptRoot,
    [switch]$Run
)

$ErrorActionPreference = 'Stop'

$csc = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
if (-not (Test-Path $csc)) {
    $csc = Join-Path $env:WINDIR 'Microsoft.NET\Framework\v4.0.30319\csc.exe'
}
if (-not (Test-Path $csc)) {
    throw 'Could not locate .NET Framework 4.x csc.exe on this machine.'
}

$src = Join-Path $PSScriptRoot 'src\BarVitals.cs'
if (-not (Test-Path $src)) {
    throw "Source file not found: $src"
}

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$outExe = Join-Path $OutDir 'BarVitals.exe'

Get-Process -Name BarVitals -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 200

& $csc /nologo /target:winexe /optimize+ /codepage:65001 /out:$outExe $src
if ($LASTEXITCODE -ne 0) {
    throw "Compilation failed with exit code $LASTEXITCODE."
}

Write-Host "Built: $outExe" -ForegroundColor Green

if ($Run) {
    Start-Process $outExe
    Write-Host 'Launched BarVitals.' -ForegroundColor Cyan
}
