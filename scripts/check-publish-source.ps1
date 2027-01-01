# Test of publish-source.ps1: on a computer where git is set up to put another name, a signature and a hook into every
# commit, the pushed commit names the no-reply address only, holds exactly the files of HEAD and brings no commit of this
# repository along. Pushes to a folder, not to GitHub. Needs a clean work tree.
#   .\scripts\check-publish-source.ps1
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$dir = Join-Path ([IO.Path]::GetTempPath()) "dntrequest-publish-test-$([guid]::NewGuid().ToString('N'))"
New-Item -ItemType Directory $dir, "$dir\hooks" | Out-Null
$slashes = $dir.Replace('\', '/')
# In two parts: here it is the e-mail publish-source.ps1 looks for in the files.
$private = 'private.person' + '@example.test'
$hook = "#!/bin/sh`necho hook >> '$slashes/hook-ran'`nexit 0`n"
foreach ($name in 'commit-msg', 'post-commit', 'pre-push', 'reference-transaction') { [IO.File]::WriteAllText("$dir\hooks\$name", $hook) }
[IO.File]::WriteAllText("$dir\included", "[author]`n`temail = $private`n[committer]`n`temail = $private`n")
# The line endings are those of the real settings, or every file would look changed.
$autocrlf = git config core.autocrlf
[IO.File]::WriteAllText("$dir\global", "[user]`n`tname = Private Person`n`temail = $private`n[commit]`n`tgpgsign = true`n[core]`n`thooksPath = $slashes/hooks`n$(if ($autocrlf) { "`tautocrlf = $autocrlf`n" })[includeIf `"gitdir:**`"]`n`tpath = $slashes/included`n")
git init --quiet --bare "$dir\remote.git"
$hostile = @{
    GIT_CONFIG_GLOBAL = "$dir\global"; GIT_AUTHOR_NAME = 'Private Person'; GIT_AUTHOR_EMAIL = $private; GIT_COMMITTER_NAME = 'Private Person'; GIT_COMMITTER_EMAIL = $private; EMAIL = $private
    GIT_CONFIG_COUNT = '1'; GIT_CONFIG_KEY_0 = 'author.email'; GIT_CONFIG_VALUE_0 = $private
}
function Publish([string]$message) {
    & (Join-Path $PSScriptRoot 'publish-source.ps1') -Login 'some-user' -UserId '12345' -Remote "$dir\remote.git" -Message $message
}
$before = @{}
foreach ($name in $hostile.Keys) { $before[$name] = [Environment]::GetEnvironmentVariable($name) }
try {
    foreach ($name in $hostile.Keys) { [Environment]::SetEnvironmentVariable($name, $hostile[$name]) }
    Publish 'First'
    Publish 'The same again'
    foreach ($name in $hostile.Keys) { if ([Environment]::GetEnvironmentVariable($name) -ne $hostile[$name]) { throw "$name was not put back." } }
} finally {
    foreach ($name in $before.Keys) { [Environment]::SetEnvironmentVariable($name, $before[$name]) }
}
$who = 'some-user <12345\+some-user@users\.noreply\.github\.com> \d+ \+0000'
function Assert-Commit([string]$parent, [string]$message) {
    $raw = (git -C "$dir\remote.git" cat-file commit main) -join "`n"
    if ($LASTEXITCODE -ne 0) { throw 'Nothing arrived.' }
    if ($raw -notmatch "^tree [0-9a-f]+\n${parent}author $who\ncommitter $who\n\n$message$") { throw "Unexpected commit:`n$raw" }
    if ((git -C "$dir\remote.git" rev-parse 'main^{tree}') -cne (git -C $root rev-parse 'HEAD^{tree}')) { throw 'The files are not those of HEAD.' }
}
Assert-Commit '' 'First'
# On top of something else, as in the public repository.
$old = git -C "$dir\remote.git" -c user.name=x -c user.email=x@example.test commit-tree 'main:scripts' -m 'Older'
git -C "$dir\remote.git" update-ref refs/heads/main $old
Publish 'On top'
Assert-Commit "parent $old\n" 'On top'
$commits = @(git -C "$dir\remote.git" cat-file --batch-all-objects --batch-check='%(objecttype)' | Where-Object { $_ -eq 'commit' }).Count
if ($commits -ne 3) { throw "$commits commits arrived, not the 3 of this test: history of this repository is among them." }
if (Test-Path "$dir\hook-ran") { throw 'A hook ran.' }
Remove-Item -Recurse -Force $dir
Write-Host 'The public commit holds the files of HEAD and names nobody but the no-reply address.'
