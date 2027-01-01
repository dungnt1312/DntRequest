param(
    [Parameter(Mandatory)][ValidatePattern('^\d+\.\d+\.\d+$')][string]$Version,
    # The public repository: the source as of each release, and the release files.
    [ValidatePattern('^[A-Za-z0-9-]+/[A-Za-z0-9._-]+$')][string]$PublicRepo = 'dungnt1312/DntRequest',
    [bool]$Prerelease = $true,
    # Looks at everything, changes nothing, and prints each command a real run would start.
    [switch]$DryRun
)
# Makes a release from this machine. The source is published as one commit; the history of this repository is not pushed.
#   checks -> version bump, tests, commit -> package-release.ps1 -> publish-source.ps1
#   -> draft release with the four files -> publish the draft -> local tag
#   .\scripts\release.ps1 0.3.0 -DryRun
#   .\scripts\release.ps1 0.3.0
# The tag comes last, so a run that failed on the way can simply be started again (delete a left-over draft first).
# PowerShell 5.1 does not stop when a native command fails: each one goes through Invoke-Step or Assert-Native.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
$tag = "v$Version"
$texts = Join-Path $root 'docs\public-release'
$notes = Join-Path $texts "release-notes-$tag.md"
$readme = Join-Path $root 'README.md'
$assets = @("DntRequest-$tag-portable.exe", "DntRequest-$tag-portable.exe.sha256", "DntRequest-$tag-windows-x64.zip", "DntRequest-$tag-windows-x64.zip.sha256") |
    ForEach-Object { Join-Path (Join-Path $root 'dist') $_ }

function Assert-Native([string]$what) {
    if ($LASTEXITCODE -ne 0) { throw "$what failed (exit code $LASTEXITCODE)." }
}

# A command that changes something: printed only in a dry run.
function Invoke-Step([string]$program, [string[]]$arguments) {
    $shown = ($arguments | ForEach-Object { if ($_ -match '\s') { "'$_'" } else { $_ } }) -join ' '
    if ($DryRun) { Write-Host "  WOULD RUN  $program $shown"; return }
    Write-Host "> $program $shown"
    & $program @arguments
    Assert-Native "$program $($arguments[0])"
}

# A condition that is not met ends a real run; a dry run names it and goes on.
function Stop-Release([string]$why) {
    if ($DryRun) { Write-Host "  WOULD STOP $why" } else { throw $why }
}

# Asks GitHub something that may not exist: the answer, or nothing.
function Get-FromGitHub([string[]]$arguments) {
    $ErrorActionPreference = 'Continue'   # in 5.1 a redirected error line would end the script
    $answer = & gh @arguments 2>$null
    if ($LASTEXITCODE -eq 0) { $answer }
}

# --- Checks (read only) ---------------------------------------------------------------------
Write-Host "Release $tag to $PublicRepo, pre-release: $Prerelease"
$changes = git status --porcelain
Assert-Native 'git status'
if ($changes) { Stop-Release 'Uncommitted changes: commit them first.' }
$branch = git rev-parse --abbrev-ref HEAD
Assert-Native 'git rev-parse'
if ($branch -ne 'main') { Stop-Release "Releases are made from main, this is '$branch'." }
$known = git tag --list $tag
Assert-Native 'git tag --list'
if ($known) { Stop-Release "Tag $tag exists already." }
foreach ($file in $notes, $readme) { if (-not (Test-Path $file)) { Stop-Release "Missing text: $file" } }
$present = @($notes, $readme | Where-Object { Test-Path $_ })
if ($present.Count) { & (Join-Path $PSScriptRoot 'check-release-leaks.ps1') -Path $present }
& (Join-Path $PSScriptRoot 'check-dependency-advisories.ps1')
if ($LASTEXITCODE -eq 1) { Stop-Release 'A dependency has a known vulnerability (see above).' }
elseif ($LASTEXITCODE -ne 0) { Stop-Release 'The dependencies could not be checked for known vulnerabilities.' }
gh auth status
Assert-Native 'gh auth status (run: gh auth login)'
$login = gh api user --jq .login
Assert-Native 'gh api user'
$userId = gh api user --jq .id
Assert-Native 'gh api user'

$repoJson = Get-FromGitHub @('repo', 'view', $PublicRepo, '--json', 'visibility,isEmpty')
$repo = if ($repoJson) { $repoJson | ConvertFrom-Json }
if ($repo -and $repo.visibility -ne 'PUBLIC') { Stop-Release "$PublicRepo is not public: the app could not read its releases." }
if ($repo -and (Get-FromGitHub @('release', 'view', $tag, '--repo', $PublicRepo, '--json', 'url'))) {
    Stop-Release "$PublicRepo has a release or draft $tag already. A left-over draft: gh release delete $tag --repo $PublicRepo"
}
Write-Host "  $PublicRepo $(if (-not $repo) { 'does not exist yet' } elseif ($repo.isEmpty) { 'is empty' } else { 'exists' })"

# --- Version, tests, commit ------------------------------------------------------------------
$cargoToml = Join-Path $root 'Cargo.toml'
$oldToml = [IO.File]::ReadAllText($cargoToml)
$newToml = ([regex]'(?m)^version\s*=\s*"[^"]+"').Replace($oldToml, "version = `"$Version`"", 1)
$bump = $newToml -cne $oldToml
if ($bump -and $DryRun) { Write-Host "  WOULD SET  version = `"$Version`" in Cargo.toml" }
if ($bump -and -not $DryRun) { [IO.File]::WriteAllText($cargoToml, $newToml) }
try {
    Invoke-Step 'cargo' @('test', '--workspace')
} catch {
    # The tree was clean, so this takes back the version only.
    git checkout -- Cargo.toml Cargo.lock
    throw
}
$pending = if ($DryRun) { $bump } else { git status --porcelain -- Cargo.toml Cargo.lock }
if ($pending) {
    Invoke-Step 'git' @('add', 'Cargo.toml', 'Cargo.lock')
    Invoke-Step 'git' @('commit', '-m', "chore(release): $tag")
}

# --- Package ---------------------------------------------------------------------------------
if ($DryRun) {
    Write-Host "  WOULD RUN  scripts\package-release.ps1 -Version $Version"
} else {
    & (Join-Path $PSScriptRoot 'package-release.ps1') -Version $Version
    foreach ($asset in $assets) { if (-not (Test-Path $asset)) { throw "Missing file: $asset" } }
}

# --- Public source --------------------------------------------------------------------------
# Before the release: GitHub puts its tag on what main is then.
if (-not $repo) {
    Invoke-Step 'gh' @('repo', 'create', $PublicRepo, '--public', '--disable-wiki', '--description', 'DntRequest: a desktop API client for you and your AI agents')
}
if ($DryRun) {
    Write-Host "  WOULD RUN  scripts\publish-source.ps1 -Login $login -UserId $userId -Remote https://github.com/$PublicRepo.git -Message 'Source of $tag'"
} else {
    & (Join-Path $PSScriptRoot 'publish-source.ps1') -Login $login -UserId $userId -Remote "https://github.com/$PublicRepo.git" -Message "Source of $tag"
}

# --- Release ---------------------------------------------------------------------------------
# A draft first: nobody, and no updater, sees a release whose files are still being uploaded.
$mark = "--prerelease=$("$Prerelease".ToLower())"
Invoke-Step 'gh' (@('release', 'create', $tag, '--repo', $PublicRepo, '--draft', $mark, '--title', "DntRequest $tag", '--notes-file', $notes) + $assets)
Invoke-Step 'gh' @('release', 'edit', $tag, '--repo', $PublicRepo, '--draft=false', $mark)
Invoke-Step 'git' @('tag', '-a', $tag, '-m', $tag)
if ($DryRun) { Write-Host 'Dry run: nothing was changed.' } else { Write-Host "Released: https://github.com/$PublicRepo/releases/tag/$tag" }
