#Requires -Version 5.1
<#
.SYNOPSIS
    Verifies that a release version matches the version declared in Cargo.toml.

.DESCRIPTION
    Compares the version passed via -Version (with or without a leading "v")
    against packages[0].version reported by `cargo metadata --format-version 1`.
    Exits 0 when both versions are equal; exits 1 when they differ, when the
    version argument is malformed, or when cargo metadata cannot be read.
    The repository root is resolved from the script location, so the script can
    be run from any working directory.

    Used by .github/workflows/release.yml (design decision D3 of the
    add-release-scoop-distribution change): the workflow fails before building
    when the tag and Cargo.toml disagree.

.EXAMPLE
    pwsh -File scripts/check-version.ps1 -Version 0.6.2
    pwsh -File scripts/check-version.ps1 -Version v0.6.2
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$Version
)

# Keep going on non-terminating errors; every failure path below exits 1
# explicitly so the exit code is deterministic on PowerShell 5.1 and 7.
$ErrorActionPreference = 'Continue'

$expected = $Version.Trim()
if ($expected.StartsWith('v')) { $expected = $expected.Substring(1) }
if ($expected -notmatch '^\d+\.\d+\.\d+') {
    Write-Host "ERROR: invalid version '$Version'; expected MAJOR.MINOR.PATCH with an optional leading v."
    exit 1
}

$repoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $repoRoot
try {
    # cargo writes progress and warnings to stderr; run the native call while
    # $ErrorActionPreference is Continue so PowerShell 7 does not turn stderr
    # output into a terminating error before the exit code is checked.
    $metadata = & cargo metadata --format-version 1 --no-deps
    $cargoExit = $LASTEXITCODE

    if ($cargoExit -ne 0) {
        Write-Host "ERROR: 'cargo metadata' failed with exit code $cargoExit."
        exit 1
    }

    $parsed = $null
    try { $parsed = (($metadata -join "`n") | ConvertFrom-Json) } catch { }
    if (-not $parsed -or -not $parsed.packages -or @($parsed.packages).Count -eq 0) {
        Write-Host 'ERROR: could not parse the output of cargo metadata.'
        exit 1
    }

    $actual = $parsed.packages[0].version
    Write-Host "Cargo.toml version : $actual"
    Write-Host "Release version    : $expected"

    if ($actual -ne $expected) {
        Write-Host "ERROR: version mismatch: release '$expected' does not match Cargo.toml '$actual'."
        exit 1
    }

    Write-Host 'OK: release version matches Cargo.toml.'
    exit 0
}
finally {
    Pop-Location
}