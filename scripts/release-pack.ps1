#Requires -Version 5.1
<#
.SYNOPSIS
    Builds the release zip dist\pingfeng-<Version>.zip from pre-built binaries.

.DESCRIPTION
    Expects `cargo build --release --bins` to have completed. Copies
    pingfeng_native.exe, pingfeng_service.exe, install-service.ps1, README.md
    and LICENSE into dist\staging, compresses them into
    dist\pingfeng-<Version>.zip and prints the SHA-256 of the result.
    Exits 0 on success; exits 1 when an input file is missing or the archive
    step fails. The repository root is resolved from the script location.

    Used by .github/workflows/release.yml so the packaging step can also be
    exercised locally.

.EXAMPLE
    pwsh -File scripts/release-pack.ps1 -Version 0.6.2
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$Version
)

$ErrorActionPreference = 'Continue'

# Only allow characters that are safe inside file names on Windows.
if ($Version -notmatch '^[0-9A-Za-z][0-9A-Za-z.\-]*$') {
    Write-Host "ERROR: invalid version '$Version' for file names."
    exit 1
}

$repoRoot = Split-Path -Parent $PSScriptRoot
$distDir = Join-Path $repoRoot 'dist'
$stagingDir = Join-Path $distDir 'staging'
$zipPath = Join-Path $distDir "pingfeng-$Version.zip"

# Inputs that must already exist.
$inputs = @(
    (Join-Path $repoRoot 'target\release\pingfeng_native.exe'),
    (Join-Path $repoRoot 'target\release\pingfeng_service.exe'),
    (Join-Path $repoRoot 'install-service.ps1'),
    (Join-Path $repoRoot 'README.md'),
    (Join-Path $repoRoot 'LICENSE')
)
$missing = @($inputs | Where-Object { -not (Test-Path $_) })
if ($missing.Count -gt 0) {
    Write-Host 'ERROR: missing required files:'
    foreach ($m in $missing) { Write-Host "  $m" }
    Write-Host "Run 'cargo build --release --bins' first."
    exit 1
}

# Fresh staging directory (owned by this script; safe to recreate).
if (Test-Path $stagingDir) { Remove-Item $stagingDir -Recurse -Force }
New-Item -ItemType Directory -Path $stagingDir -Force | Out-Null
foreach ($f in $inputs) { Copy-Item $f $stagingDir -Force }

# Replace any stale zip for this version.
if (Test-Path $zipPath) { Remove-Item $zipPath -Force }

Compress-Archive -Path (Join-Path $stagingDir '*') -DestinationPath $zipPath
if (-not (Test-Path $zipPath)) {
    Write-Host "ERROR: Compress-Archive did not produce $zipPath"
    exit 1
}

$staged = Get-ChildItem $stagingDir | Select-Object -ExpandProperty Name
$hash = (Get-FileHash -Algorithm SHA256 -Path $zipPath).Hash
Write-Host "Staged files: $($staged -join ', ')"
Write-Host "Created: $zipPath"
Write-Host "SHA-256 : $hash"
exit 0