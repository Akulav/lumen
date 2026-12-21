# Ships a release: verifies what the Release workflow will check, pushes main, then tags vX.Y.Z and
# pushes the tag. The tag starts .github/workflows/release.yml (checks, the 3 builds, SHA256SUMS.txt,
# the release). See docs/RELEASING.md.
#
#   1. npm run version:bump [patch|minor|major|x.y.z]   (bumps package.json + Cargo.toml, adds CHANGELOG entry)
#   2. describe the release in CHANGELOG.md, commit it  ("Release vX.Y.Z")
#   3. npm run release                                    (this script)
param([switch]$NoPush)
$ErrorActionPreference = "Continue"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
trap { Write-Host "`nERROR: $_" -ForegroundColor Red; exit 1 }

# git may not be on PATH (GitHub Desktop ships its own copy)
$git = (Get-Command git -ErrorAction SilentlyContinue).Source
if (-not $git) {
    $git = Get-ChildItem "$env:LOCALAPPDATA\GitHubDesktop" -Recurse -Filter git.exe -ErrorAction SilentlyContinue |
        Where-Object FullName -like '*\cmd\git.exe' | Sort-Object LastWriteTime -Descending | Select-Object -First 1 -ExpandProperty FullName
}
if (-not $git) { throw "git not found (install Git or GitHub Desktop)" }

$version = (Get-Content package.json -Raw | ConvertFrom-Json).version
$cargo = ([regex]'(?m)^version\s*=\s*"([^"]+)"').Match([IO.File]::ReadAllText("$root\src-tauri\Cargo.toml")).Groups[1].Value
if ($version -ne $cargo) { throw "package.json ($version) and Cargo.toml ($cargo) differ - use npm run version:bump" }
$tag = "v$version"

# release notes must exist and be filled in (the workflow uses them as the release body)
& "$PSScriptRoot\release-notes.ps1" -Version $version | Out-Null

if (& $git status --porcelain) { throw "working tree has uncommitted changes - commit them first" }
$branch = (& $git rev-parse --abbrev-ref HEAD).Trim()
if ($branch -ne "main") { throw "releases are published from main (you are on $branch)" }
& $git ls-remote --exit-code --tags origin "refs/tags/$tag" | Out-Null
if ($LASTEXITCODE -eq 0) { throw "$tag is already released - bump the version first" }

if ($NoPush) {
    Write-Host "Ready: $tag on main. Run without -NoPush to push main and the tag." -ForegroundColor Yellow
    exit 0
}
Write-Host "Pushing main ($((& $git rev-parse --short HEAD).Trim())) and $tag" -ForegroundColor Cyan
& $git push origin main
if ($LASTEXITCODE -ne 0) { throw "git push failed" }
& $git tag $tag
if ($LASTEXITCODE -ne 0) { throw "could not create $tag" }
& $git push origin $tag
if ($LASTEXITCODE -ne 0) { throw "pushing $tag failed - retry with: git push origin $tag" }
Write-Host "`nPushed. The Release workflow is now building ${tag}:" -ForegroundColor Green
Write-Host "  https://github.com/Akulav/lumen/actions"
