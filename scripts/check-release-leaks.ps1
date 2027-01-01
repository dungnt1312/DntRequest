param(
    [Parameter(Mandatory)][string[]]$Path,
    # Source files: made-up user folders in tests are fine there, those of this user are not.
    [switch]$Source
)
# Searches files that are about to be published (exe, zip contents, texts) for things that belong to this machine:
# the user folder, the source folder, the git e-mail, access tokens. Prints each find with some text
# around it and fails when there is one. Text in an exe is found as 8-bit and as UTF-16.
#   .\scripts\check-release-leaks.ps1 -Path README.md, some\file.exe
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot

$rules = [ordered]@{
    'user folder'  = '[A-Za-z]:[\\/]+Users[\\/]+(?!<|%|\{)[A-Za-z0-9._ -]+[\\/]'
    'user name'    = '[\\/]' + [regex]::Escape($env:USERNAME) + '[\\/]'
    'source folder' = ($root -split '[\\/]' | ForEach-Object { [regex]::Escape($_) }) -join '[\\/]+'
    'access token' = '(?-i:(ghp_|gho_|glpat-|xox[bp]-|sk_live_)[A-Za-z0-9]{16,}|github_pat_[A-Za-z0-9]{16,}|(?<![A-Za-z0-9])(sk-(proj-|ant-)?|AKIA)(?=[A-Za-z]*\d)[A-Za-z0-9]{16,})'
}
if ($Source) { $rules.Remove('user folder') }
$email = git config user.email
if ($LASTEXITCODE -eq 0 -and $email) { $rules['git e-mail'] = [regex]::Escape($email) }

$found = 0
foreach ($file in $Path) {
    $bytes = [IO.File]::ReadAllBytes((Resolve-Path $file).ProviderPath)
    # Without its zero bytes UTF-16 text of ASCII letters reads like 8-bit text.
    $text = [Text.Encoding]::GetEncoding(28591).GetString($bytes).Replace("$([char]0)", '')
    foreach ($rule in $rules.Keys) {
        $hits = [regex]::Matches($text, $rules[$rule], 'IgnoreCase')
        if ($hits.Count -eq 0) { continue }
        $found += $hits.Count
        Write-Host "$(Split-Path $file -Leaf): $rule, $($hits.Count) times, for example:"
        $hits | ForEach-Object {
            $end = [Math]::Min($text.Length, $_.Index + 140)
            ($text.Substring($_.Index, $end - $_.Index) -split '[^\x20-\x7e]')[0]
        } | Sort-Object -Unique | Select-Object -First 15 | ForEach-Object { Write-Host "    $_" }
    }
}
if ($found -gt 0) { throw "$found finds: do not publish these files." }
Write-Host "Nothing of this machine found in $($Path.Count) file(s)."
