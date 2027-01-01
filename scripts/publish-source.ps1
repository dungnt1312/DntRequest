param(
    # GitHub account and its number: they make the no-reply address.
    [Parameter(Mandatory)][ValidatePattern('^[A-Za-z0-9-]+$')][string]$Login,
    [Parameter(Mandatory)][ValidatePattern('^\d+$')][string]$UserId,
    # Where the commit goes. check-publish-source.ps1 gives a folder instead.
    [Parameter(Mandatory)][string]$Remote,
    # One line.
    [Parameter(Mandatory)][ValidatePattern('^[^\r\n]+$')][string]$Message,
    # Does everything but the push.
    [switch]$DryRun
)
# Puts the source as of HEAD on top of the public repository, as one commit with the same files. The commits of this repository
# are not pushed: git sends what the new commit leads to, which is its files and what is public already.
# A commit is public for good, so it names GitHub's no-reply address and nobody else. git takes names, addresses, keys and
# hooks from many places (GIT_* variables, global and system config, includeIf): none of them is read here, and the
# finished commit is read back before the push. It is never forced.
#   .\scripts\publish-source.ps1 -Login name -UserId 123 -Remote https://github.com/name/repo.git -Message 'Source of v1.2.3'
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$email = "$UserId+$Login@users.noreply.github.com"
$now = [DateTimeOffset]::UtcNow.ToString("yyyy-MM-dd'T'HH:mm:ss'+0000'", [Globalization.CultureInfo]::InvariantCulture)   # UTC: no time zone of the user
$isolated = [ordered]@{
    GIT_CONFIG_NOSYSTEM = '1'
    GIT_CONFIG_SYSTEM   = 'NUL'
    GIT_CONFIG_GLOBAL   = 'NUL'
    GIT_AUTHOR_NAME     = $Login
    GIT_AUTHOR_EMAIL    = $email
    GIT_AUTHOR_DATE     = $now
    GIT_COMMITTER_NAME  = $Login
    GIT_COMMITTER_EMAIL = $email
    GIT_COMMITTER_DATE  = $now
}
$safe = @('-C', $root, '-c', 'push.gpgsign=false', '-c', 'push.followTags=false', '-c', 'core.hooksPath=NUL', '-c', 'core.quotePath=false')
$online = $safe + @('-c', 'credential.helper=', '-c', 'credential.helper=!gh auth git-credential')

function Invoke-Git([string[]]$arguments) {
    & git @arguments
    if ($LASTEXITCODE -ne 0) { throw "git failed (exit code $LASTEXITCODE): $arguments" }
}

# --- What is about to be public --------------------------------------------------------------
# With the settings of the user: line endings of the work tree depend on them. The leak check also looks for their e-mail.
if (Invoke-Git @('-C', $root, 'status', '--porcelain')) { throw 'Uncommitted changes: commit them first.' }
$tracked = @(Invoke-Git @('-C', $root, '-c', 'core.quotePath=false', 'ls-files'))
& (Join-Path $PSScriptRoot 'check-release-leaks.ps1') -Source -Path @($tracked | ForEach-Object { Join-Path $root $_ })

$before = @{}
Get-ChildItem Env: | Where-Object { $_.Name -like 'GIT_*' -or $_.Name -eq 'EMAIL' } | ForEach-Object { $before[$_.Name] = $_.Value }
try {
    foreach ($name in $before.Keys) { [Environment]::SetEnvironmentVariable($name, $null) }
    foreach ($name in $isolated.Keys) { [Environment]::SetEnvironmentVariable($name, $isolated[$name]) }

    $tree = Invoke-Git ($safe + @('rev-parse', 'HEAD^{tree}'))
    $found = Invoke-Git ($online + @('ls-remote', $Remote, 'refs/heads/main'))
    $parent = if ($found) { ($found -split '\s')[0] }
    if ($parent) {
        Invoke-Git ($online + @('fetch', '--quiet', '--no-tags', '--no-write-fetch-head', $Remote, 'refs/heads/main'))
        if ((Invoke-Git ($safe + @('rev-parse', "$parent^{tree}"))) -ceq $tree) {
            Write-Host '  The public source is the same already.'
            return
        }
    }
    # --- One commit ---------------------------------------------------------------------------
    $commit = Invoke-Git ($safe + @('commit-tree', $tree, '-m', $Message) + $(if ($parent) { @('-p', $parent) } else { @() }))
    # As it is stored: another parent, a signature or anything else would be one more line.
    $lines = @(Invoke-Git ($safe + @('cat-file', 'commit', $commit)))
    $seconds = [DateTimeOffset]::Parse($now.Replace('+0000', 'Z'), [Globalization.CultureInfo]::InvariantCulture).ToUnixTimeSeconds()
    $who = "$Login <$email> $seconds +0000"
    $wanted = @("tree $tree") + $(if ($parent) { @("parent $parent") } else { @() }) + @("author $who", "committer $who", '', $Message)
    if (($lines -join "`n") -cne ($wanted -join "`n")) { throw "Unexpected lines in the commit, nothing was pushed:`n$($lines -join "`n")" }
    Write-Host "  $($tracked.Count) files in one commit by $Login <$email>, on top of $(if ($parent) { $parent.Substring(0, 7) } else { 'nothing' })."
    if ($DryRun) { Write-Host "  WOULD PUSH $commit to main of $Remote"; return }
    Invoke-Git ($online + @('push', '--quiet', '--no-follow-tags', $Remote, "${commit}:refs/heads/main"))
    Write-Host "  Pushed $($commit.Substring(0, 7)) to $Remote"
} finally {
    foreach ($name in $isolated.Keys) { [Environment]::SetEnvironmentVariable($name, $null) }
    foreach ($name in $before.Keys) { [Environment]::SetEnvironmentVariable($name, $before[$name]) }
}
