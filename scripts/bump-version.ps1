#Requires -Version 7
<#
.SYNOPSIS
    Bumps the nexthop version in the manifest and lockfiles.

.DESCRIPTION
    Updates src-tauri/Cargo.toml to the supplied version, then refreshes
    both Cargo.lock files so they stay in sync.

    Run from the repo root.

.PARAMETER Version
    The new SemVer version, e.g. "0.2.1" or "0.3.0-rc.1".

.EXAMPLE
    ./scripts/bump-version.ps1 0.2.1
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true, Position = 0)]
    [string]$Version
)

$ErrorActionPreference = 'Stop'

$SemverPattern = '^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?$'
if ($Version -notmatch $SemverPattern) {
    throw "Not a valid SemVer string: '$Version' (expected MAJOR.MINOR.PATCH[-PRERELEASE][+BUILD])"
}

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$CargoToml = Join-Path $RepoRoot 'src-tauri/Cargo.toml'

if (-not (Test-Path $CargoToml)) { throw "Missing manifest: $CargoToml" }

function Update-FirstMatch {
    param(
        [string]$Path,
        [string]$Pattern,
        [string]$Replacement,
        [string]$Label
    )
    $content = Get-Content -Raw -LiteralPath $Path
    if ($content -notmatch $Pattern) {
        throw "Could not find $Label in $Path (pattern: $Pattern)"
    }
    $new = [regex]::Replace($content, $Pattern, $Replacement, 1)
    if ($new -eq $content) {
        Write-Host "  $Label : already at target (no change)"
    } else {
        Set-Content -LiteralPath $Path -Value $new -NoNewline
        Write-Host "  $Label : updated"
    }
}

Write-Host "Bumping nexthop to $Version"
Write-Host ""

Write-Host "src-tauri/Cargo.toml"
Update-FirstMatch -Path $CargoToml `
    -Pattern '(?m)^(version\s*=\s*")[^"]+(")' `
    -Replacement "`${1}$Version`${2}" `
    -Label 'version'

Write-Host ""
Write-Host "Refreshing the Cargo.lock files"
Push-Location $RepoRoot
try {
    # `cargo metadata` rewrites Cargo.lock to match the workspace manifests
    # while respecting existing locked versions for transitive deps. This
    # keeps the bump surgical (workspace-member version only). Use
    # `cargo update --workspace` in a separate, explicit commit when you
    # actually want to refresh transitives.
    foreach ($manifest in 'Cargo.toml', 'src-tauri/fuzz/Cargo.toml') {
        & cargo metadata --format-version 1 --quiet --manifest-path $manifest | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "cargo metadata failed with exit code $LASTEXITCODE" }
    }
} finally {
    Pop-Location
}

Write-Host ""
Write-Host "Done. Next steps:"
Write-Host "  1. Update CHANGELOG.md (move [Unreleased] entries to [$Version] with today's date)"
Write-Host "  2. git add -A && git commit -S -m `"Release $Version`""
Write-Host "  3. git tag -s v$Version -m `"Release $Version`""
Write-Host "  4. git push origin master --tags"
Write-Host "  5. gh release create v$Version --notes-file <(awk ...)"
