param([switch]$Check)
# Writes docs\public-release\THIRD-PARTY-NOTICES.txt: every crate that is compiled into the Windows exe with its version
# and licence, then the licence texts as the packages ship them. Works offline, from Cargo.lock and the
# local cargo registry. -Check writes nothing and fails when the file is out of date (package-release.ps1 does this).
# A licence outside $known stops the script: read it and decide, do not just add it.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
$outFile = Join-Path $root 'docs\public-release\THIRD-PARTY-NOTICES.txt'
$platform = 'x86_64-pc-windows-msvc'
$known = 'MIT', 'Apache-2.0', 'Apache-2.0 WITH LLVM-exception', 'ISC', 'BSD-2-Clause', 'BSD-3-Clause', 'Zlib', '0BSD', 'BSL-1.0', 'CC0-1.0', 'MIT-0',
    'Unlicense', 'Unicode-3.0', 'CDLA-Permissive-2.0', 'MPL-2.0'

# cargo writes UTF-8; Windows PowerShell would read it in the console's code page.
[Console]::OutputEncoding = New-Object Text.UTF8Encoding($false)
$metadata = cargo metadata --format-version 1 --locked --offline --filter-platform $platform | Out-String | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) { throw 'cargo metadata failed.' }
$tree = cargo tree -p req-app --locked --offline --target $platform -e normal --prefix none -f '{p}'
if ($LASTEXITCODE -ne 0) { throw 'cargo tree failed.' }
$byName = @{}
foreach ($package in $metadata.packages) { $byName["$($package.name) v$($package.version)"] = $package }
$names = [string[]]@($tree | ForEach-Object { ($_ -replace ' \(.*$', '').Trim() } | Where-Object { $_ } | Select-Object -Unique)
[Array]::Sort($names, [StringComparer]::Ordinal)

$rows = New-Object Collections.Generic.List[string]
$texts = [ordered]@{}   # licence text -> crates that ship it
$bare = New-Object Collections.Generic.List[string]
foreach ($name in $names) {
    $package = $byName[$name]
    if (-not $package) { throw "$name is not in cargo metadata." }
    if (-not $package.source) { continue }   # the app's own crates
    $licence = $package.license
    $parts = @("$licence" -split '\s+(?:OR|AND)\s+|\s*/\s*' | ForEach-Object { $_.Trim('(', ')', ' ') })
    foreach ($part in $parts) { if ($known -notcontains $part) { throw "$name has the licence '$licence': check it before a release." } }
    $rows.Add(('{0,-44} {1}' -f $name, $licence))

    $folder = Split-Path $package.manifest_path
    $files = @(Get-ChildItem $folder -Recurse -File | Where-Object {
            $_.Name -match '^(LICEN[CS]E|COPYING|COPYRIGHT|NOTICE|UNLICENSE)' -and $_.Extension -notmatch '^\.(rs|svg|json)$' -and
            $_.FullName.Substring($folder.Length) -notmatch '\\(tests?|html5lib-tests|xml5lib-tests|examples|benches)\\'
        } | Sort-Object FullName)
    # A choice of licences: the MIT text alone is enough where the package has it.
    $mit = @($files | Where-Object { $_.Name -match '^LICEN[CS]E[-_.]MIT' -and $_.DirectoryName -eq $folder })
    if ($mit.Count -and $licence -match '\sOR\s|/' -and $licence -notmatch '\sAND\s') {
        $files = @($files | Where-Object { $_.DirectoryName -ne $folder -or $_.Name -match '^(NOTICE|COPYRIGHT)|MIT' })
    }
    if ($files.Count -eq 0) { $bare.Add("$name ($licence), authors: $(@($package.authors) -join ', '), $($package.repository)") }
    foreach ($file in $files) {
        $text = [IO.File]::ReadAllText($file.FullName).Replace("`r`n", "`n").Trim()
        if (-not $text) { continue }
        if (-not $texts.Contains($text)) { $texts[$text] = New-Object Collections.Generic.List[string] }
        if (-not $texts[$text].Contains($name)) { $texts[$text].Add($name) }
    }
}

$line = '-' * 100
$out = New-Object Text.StringBuilder
[void]$out.Append(@"
THIRD-PARTY NOTICES OF DNTREQUEST

DntRequest contains the open source software listed here. Each part stays under its own licence; the licence
texts follow the list. Where a package offers a choice ("OR", "/"), DntRequest uses it under the MIT licence if that is
one of the choices. This file is made by a script from the packages the program is compiled from.

Also contained:
- Icons from Lucide (https://lucide.dev), ISC licence; some come from Feather, MIT licence. Text below.
- SQLite (https://sqlite.org), in the public domain, through the package libsqlite3-sys.
- The Rust standard library (https://www.rust-lang.org), MIT OR Apache-2.0, copyright The Rust Project Contributors.

Source code under the Mozilla Public License 2.0: the package option-ext is used unchanged; its source is at
https://crates.io/crates/option-ext and https://github.com/soc/option-ext.

PACKAGES ($($rows.Count))


"@.Replace("`r`n", "`n"))
[void]$out.Append(($rows -join "`n") + "`n`n")
if ($bare.Count) {
    [void]$out.Append("Packages that come without a licence file. The licence they name is that of the standard texts below:`n`n")
    [void]$out.Append(($bare -join "`n") + "`n`n")
}
[void]$out.Append("LICENCE TEXTS`n`n")
$lucide = [IO.File]::ReadAllText((Join-Path $root 'crates\req-app\assets\icons\app\LICENSE-LUCIDE')).Replace("`r`n", "`n").Trim()
if (-not $texts.Contains($lucide)) { $texts[$lucide] = New-Object Collections.Generic.List[string] }
$texts[$lucide].Add('Lucide icons in DntRequest')
foreach ($text in $texts.Keys) { [void]$out.Append("$line`nUsed by: $($texts[$text] -join ', ')`n$line`n`n$text`n`n") }
$result = $out.ToString()

if ($Check) {
    $current = if (Test-Path $outFile) { [IO.File]::ReadAllText($outFile).Replace("`r`n", "`n") } else { '' }
    if ($current -cne $result) { throw 'THIRD-PARTY-NOTICES.txt is out of date: run scripts\make-third-party-notices.ps1 and commit it.' }
    Write-Host "Third-party notices are up to date ($($rows.Count) packages)."
    return
}
New-Item -ItemType Directory -Force (Split-Path $outFile) | Out-Null
[IO.File]::WriteAllText($outFile, $result, (New-Object Text.UTF8Encoding($false)))
Write-Host "$($rows.Count) packages, $($texts.Count) texts, $($bare.Count) without a licence file."
