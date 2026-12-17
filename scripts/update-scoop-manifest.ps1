#Requires -Version 5.1
<#
.SYNOPSIS
    Updates the Scoop manifest bucket\pingfeng.json for a new release.

.DESCRIPTION
    Computes the SHA-256 of dist\pingfeng-<Version>.zip, rewrites the
    version, url and hash fields of bucket\pingfeng.json (url and hash are
    updated under architecture.64bit when the manifest keeps them there,
    otherwise at the top level) and, with -Push,
    commits the change and pushes it to origin/master (the release workflow
    runs this with GITHUB_TOKEN and -Push). Without -Push the script only
    rewrites the JSON file and leaves git alone, which makes it safe to run
    locally. Exits 0 on success (including "already up to date"); exits 1 on
    any failure. The repository root is resolved from the script location.

    Design decisions D5/D6 of the add-release-scoop-distribution change: the
    manifest lives in bucket/ of this repo so GITHUB_TOKEN can push the
    update back to master without a PAT.

.EXAMPLE
    pwsh -File scripts/update-scoop-manifest.ps1 -Version 0.6.2
    pwsh -File scripts/update-scoop-manifest.ps1 -Version 0.6.2 -Push
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$Version,
    [switch]$Push
)

$ErrorActionPreference = 'Continue'

$repoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $repoRoot
try {
    if ($Version -notmatch '^[0-9A-Za-z][0-9A-Za-z.\-]*$') {
        Write-Host "ERROR: invalid version '$Version'."
        exit 1
    }

    $zipPath = Join-Path $repoRoot "dist\pingfeng-$Version.zip"
    if (-not (Test-Path $zipPath)) {
        Write-Host "ERROR: release zip not found: $zipPath"
        exit 1
    }
    $hash = (Get-FileHash -Algorithm SHA256 -Path $zipPath).Hash

    if ($Push) {
        # Put the manifest commit on top of the current master tip so the push
        # is a fast-forward even when the release tag points at an older commit.
        & git fetch origin master
        if ($LASTEXITCODE -ne 0) { Write-Host 'ERROR: git fetch origin master failed.'; exit 1 }
        & git checkout -B pingfeng-manifest origin/master
        if ($LASTEXITCODE -ne 0) { Write-Host 'ERROR: could not check out origin/master.'; exit 1 }
    }

    $manifestPath = Join-Path $repoRoot 'bucket\pingfeng.json'
    if (-not (Test-Path $manifestPath)) {
        Write-Host "ERROR: Scoop manifest not found: $manifestPath"
        Write-Host 'Create bucket\pingfeng.json first (openspec change add-release-scoop-distribution, task 2.1).'
        exit 1
    }

    # Repository slug for the download URL: GITHUB_REPOSITORY is set in
    # Actions; fall back to the origin remote for local runs.
    $slug = $env:GITHUB_REPOSITORY
    if (-not $slug) {
        $remote = & git config --get remote.origin.url
        if ($remote -match 'github\.com[:/]([^/]+/[^/]+?)(\.git)?/?$') { $slug = $Matches[1] }
    }
    if (-not $slug) {
        Write-Host 'ERROR: could not determine the repository slug (owner/repo).'
        exit 1
    }

    $json = Get-Content -Path $manifestPath -Raw -Encoding UTF8 | ConvertFrom-Json
    if (-not $json) { Write-Host "ERROR: could not parse $manifestPath"; exit 1 }

    # Manifests keep url/hash either at the top level or under
    # architecture.64bit. Refresh every copy that already exists (so no
    # stale field survives) and, when neither location has them, create
    # them under architecture.64bit if present, else at the top level.
    # Add-Member -Force covers existing and missing properties alike because
    # plain assignment fails when the property does not exist yet
    # (PSCustomObject from ConvertFrom-Json).
    $has64 = ($null -ne $json.architecture) -and ($null -ne $json.architecture.'64bit')
    $url = "https://github.com/$slug/releases/download/v$Version/pingfeng-$Version.zip"
    $json | Add-Member -NotePropertyName version -NotePropertyValue $Version -Force
    if ($has64) {
        $t64 = $json.architecture.'64bit'
        $t64 | Add-Member -NotePropertyName url  -NotePropertyValue $url  -Force
        $t64 | Add-Member -NotePropertyName hash -NotePropertyValue $hash -Force
    }
    $topUrl  = $json.PSObject.Properties['url']
    $topHash = $json.PSObject.Properties['hash']
    if ($topUrl -or -not $has64) { $json | Add-Member -NotePropertyName url  -NotePropertyValue $url  -Force }
    if ($topHash -or -not $has64) { $json | Add-Member -NotePropertyName hash -NotePropertyValue $hash -Force }
    $updated = $json | ConvertTo-Json -Depth 10

    # Write UTF-8 without BOM so the manifest stays parser-friendly on
    # PowerShell 5.1, where Set-Content -Encoding UTF8 would add a BOM.
    [System.IO.File]::WriteAllText($manifestPath, $updated + [Environment]::NewLine, (New-Object System.Text.UTF8Encoding($false)))

    Write-Host 'Updated bucket\pingfeng.json:'
    Write-Host "  version: $Version"
    Write-Host "  url    : $url"
    Write-Host "  hash   : $hash"

    if (-not $Push) {
        Write-Host 'Local mode: manifest rewritten but not committed. The workflow passes -Push to commit and push.'
        exit 0
    }

    $status = & git status --porcelain -- bucket/pingfeng.json
    if (-not $status) {
        Write-Host 'Manifest already up to date; nothing to commit.'
        exit 0
    }

    & git config user.name 'github-actions[bot]'
    & git config user.email '41898282+github-actions[bot]@users.noreply.github.com'
    & git add bucket/pingfeng.json
    & git commit -m "chore(scoop): update manifest to v$Version"
    if ($LASTEXITCODE -ne 0) { Write-Host 'ERROR: git commit failed.'; exit 1 }

    & git push origin HEAD:master
    if ($LASTEXITCODE -ne 0) { Write-Host 'ERROR: git push origin HEAD:master failed.'; exit 1 }
    Write-Host 'Pushed the manifest update to origin/master.'
    exit 0
}
finally {
    Pop-Location
}