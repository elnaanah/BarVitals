<#
.SYNOPSIS
    Updates Scoop (bucket/barvitals.json) and WinGet manifests with a release version and SHA256 hash.
.EXAMPLE
    .\packaging\update-manifests.ps1 -Version 2.1.0 -Sha256 <64-hex-hash>
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][string]$Sha256
)

$ErrorActionPreference = "Stop"
$Sha256 = $Sha256.Trim().ToUpperInvariant()
if ($Sha256 -notmatch '^[0-9A-F]{64}$') {
    throw "Invalid SHA256 hash: $Sha256"
}

$repoRoot = Split-Path -Parent $PSScriptRoot
$url = "https://github.com/elnaanah/BarVitals/releases/download/v$Version/BarVitals.exe"

$utf8NoBom = New-Object System.Text.UTF8Encoding($false)

# 1. Update Scoop manifest (lowercase hash is Scoop convention; preserve v$version in autoupdate)
$scoopPath = Join-Path $repoRoot "bucket\barvitals.json"
$scoopJson = Get-Content $scoopPath -Raw
$scoopJson = [regex]::Replace($scoopJson, '"version"\s*:\s*"[^"]+"', "`"version`": `"$Version`"")
$scoopJson = [regex]::Replace($scoopJson, '"url"\s*:\s*"https://github\.com/elnaanah/BarVitals/releases/download/v[0-9]+\.[0-9]+\.[0-9]+/BarVitals\.exe"', "`"url`": `"$url`"")
$scoopJson = [regex]::Replace($scoopJson, '"hash"\s*:\s*"[0-9a-fA-F]{64}"', "`"hash`": `"$($Sha256.ToLowerInvariant())`"")
[System.IO.File]::WriteAllText($scoopPath, $scoopJson, $utf8NoBom)

# 2. Update WinGet manifests (uppercase hash is WinGet convention)
$wingetDir = Join-Path $repoRoot "packaging\winget\manifests\e\elnaanah\BarVitals\$Version"
if (-not (Test-Path $wingetDir)) {
    $latestExisting = Get-ChildItem (Join-Path $repoRoot "packaging\winget\manifests\e\elnaanah\BarVitals") -Directory | Sort-Object Name -Descending | Select-Object -First 1
    if ($latestExisting) {
        Copy-Item -Path $latestExisting.FullName -Destination $wingetDir -Recurse -Force
    } else {
        throw "No existing WinGet manifest directory found to clone."
    }
}

foreach ($file in Get-ChildItem $wingetDir -Filter "*.yaml") {
    $text = Get-Content $file.FullName -Raw
    $text = [regex]::Replace($text, '(?m)^PackageVersion:\s*.+$', "PackageVersion: $Version")
    $text = [regex]::Replace($text, '(?m)^(\s*InstallerUrl:\s*).+$', "`${1}$url")
    $text = [regex]::Replace($text, '(?m)^(\s*InstallerSha256:\s*).+$', "`${1}$Sha256")
    $text = [regex]::Replace($text, '(?m)^ReleaseNotesUrl:\s*.+$', "ReleaseNotesUrl: https://github.com/elnaanah/BarVitals/releases/tag/v$Version")
    [System.IO.File]::WriteAllText($file.FullName, $text, $utf8NoBom)
}

Write-Host "Updated Scoop and WinGet manifests for v$Version (SHA256: $Sha256)" -ForegroundColor Green
