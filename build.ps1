<#
.SYNOPSIS
    Compiles BarVitals v2.0 (Rust + DirectWrite + Pure-Rust SDF) into a standalone native x64 executable.
#>
[CmdletBinding()]
param(
    [string]$OutDir = (Join-Path $PSScriptRoot "dist")
)

$ErrorActionPreference = "Stop"

$cargo = Get-Command cargo -ErrorAction SilentlyContinue
if (-not $cargo) {
    $fallback = Join-Path $env:USERPROFILE ".cargo\bin\cargo.exe"
    if (Test-Path $fallback) {
        $env:Path = "$(Join-Path $env:USERPROFILE '.cargo\bin');$env:Path"
        $cargo = Get-Command cargo -ErrorAction Stop
    } else {
        throw "Rust toolchain (cargo) was not found. Install Rust from https://rustup.rs/ or download a prebuilt BarVitals.exe from GitHub Releases."
    }
}

Push-Location $PSScriptRoot
try {
    & cargo build --release
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build --release failed with exit code $LASTEXITCODE"
    }
} finally {
    Pop-Location
}

$builtExe = Join-Path $PSScriptRoot "target\release\BarVitals.exe"
if (-not (Test-Path $builtExe)) {
    throw "Expected binary not found at $builtExe"
}

New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
$outExe = Join-Path $OutDir "BarVitals.exe"
Copy-Item $builtExe $outExe -Force

$sizeKb = [math]::Round((Get-Item $outExe).Length / 1KB, 1)
Write-Host "Built BarVitals v2.0 -> $outExe ($sizeKb KB)" -ForegroundColor Green
