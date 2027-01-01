param(
    [Parameter(Mandatory)][ValidatePattern('^\d+\.\d+\.\d+$')][string]$Version,
    # The same steps with a quicker compile without optimisation; the files go to dist\rehearsal. Not for publishing.
    [switch]$Rehearsal
)
# Compiles and packages the release files of vX.Y.Z into dist\ (git-ignored):
#   DntRequest-vX.Y.Z-portable.exe        the program, one file (the self-updater installs this one)
#   DntRequest-vX.Y.Z-windows-x64.zip     ReqStudio.exe, README.txt, LICENSE.txt, THIRD-PARTY-NOTICES.txt
#   <each>.sha256                         "<HEX>  <file name>\n"
# Called by release.ps1; can be run alone:   .\scripts\package-release.ps1 0.3.0
# Publishes nothing. Has a CARGO_TARGET_DIR of its own, so the exe of a running app is never overwritten.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$tag = "v$Version"
$texts = Join-Path $root 'docs\public-release'
$outDir = Join-Path $root $(if ($Rehearsal) { 'dist\rehearsal' } else { 'dist' })
$compileDir = Join-Path $root 'target-release-build'

# The exe says the version of Cargo.toml; its file name must say the same.
$cargoVersion = (Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version\s*=\s*"(.+)"').Matches[0].Groups[1].Value
if ($cargoVersion -ne $Version) { throw "Cargo.toml version is $cargoVersion, not $Version." }
& (Join-Path $PSScriptRoot 'make-third-party-notices.ps1') -Check

# --- Compile --------------------------------------------------------------------------------
# Panic messages hold source paths. They are renamed, or the exe would show the user's name and folders. The last
# matching rule wins, so the widest comes first. C code (tree-sitter) needs the option of its own compiler.
# crt-static: without it the exe needs VCRUNTIME140.dll, which a fresh Windows does not have.
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$rustFlags = @(
    "--remap-path-prefix=$env:USERPROFILE=home",
    "--remap-path-prefix=$cargoHome=cargo",
    "--remap-path-prefix=$root=app",
    '-Ctarget-feature=+crt-static'
)
$cargoArguments = @('build', '-p', 'req-app', '--locked')
if (-not $Rehearsal) { $cargoArguments += '--release' }

$compileEnv = @{
    CARGO_TARGET_DIR         = $compileDir
    CARGO_ENCODED_RUSTFLAGS  = $rustFlags -join [char]0x1f
    CFLAGS                   = "`"/d1trimfile:$env:USERPROFILE\\`""
    CC_SHELL_ESCAPED_FLAGS   = '1'
}
# With debug assertions assets are read from the source folder and shaders keep debug data, both with paths.
if ($Rehearsal) { $compileEnv['CARGO_PROFILE_DEV_DEBUG_ASSERTIONS'] = 'false' }
$before = @{}
foreach ($name in $compileEnv.Keys) { $before[$name] = [Environment]::GetEnvironmentVariable($name) }
try {
    foreach ($name in $compileEnv.Keys) { [Environment]::SetEnvironmentVariable($name, $compileEnv[$name]) }
    cargo @cargoArguments
    if ($LASTEXITCODE -ne 0) { throw 'Compile failed.' }
} finally {
    foreach ($name in $before.Keys) { [Environment]::SetEnvironmentVariable($name, $before[$name]) }
}
$builtExe = Join-Path $compileDir $(if ($Rehearsal) { 'debug\ReqStudio.exe' } else { 'release\ReqStudio.exe' })
if (-not (Test-Path $builtExe)) { throw "Compiled exe not found: $builtExe" }

# --- Check the exe --------------------------------------------------------------------------
# The updater asks a downloaded exe the same question before it installs it. Opens no window.
$selfCheck = Start-Process $builtExe -ArgumentList '--self-check' -Wait -PassThru -WindowStyle Hidden
if ($selfCheck.ExitCode -ne 0) { throw "The exe failed its self-check (exit code $($selfCheck.ExitCode))." }
# The updater installs an exe only if its version resource names the version of the release (crates/req-app/build.rs).
$embedded = [Diagnostics.FileVersionInfo]::GetVersionInfo($builtExe).FileVersionRaw
if ("$embedded" -ne "$Version.0") { throw "The exe says it is version '$embedded', not $Version.0: no app could update to it." }
$exeText = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes($builtExe))
if ($exeText.IndexOf('VCRUNTIME140', [StringComparison]::OrdinalIgnoreCase) -ge 0) { throw 'The exe needs VCRUNTIME140.dll.' }
# The DLLs it imports come from System32 only, not from the folder it was downloaded to (crates/req-app/build.rs).
# PE32+: data directory 10 is the load configuration, its DependentLoadFlags stand at 0x4e.
$exeBytes = [IO.File]::ReadAllBytes($builtExe)
$pe = [BitConverter]::ToInt32($exeBytes, 0x3c)
$config = [BitConverter]::ToUInt32($exeBytes, $pe + 24 + 112 + 80)
$section = $pe + 24 + [BitConverter]::ToUInt16($exeBytes, $pe + 20)
while ($config -lt [BitConverter]::ToUInt32($exeBytes, $section + 12) -or $config -ge [BitConverter]::ToUInt32($exeBytes, $section + 12) + [BitConverter]::ToUInt32($exeBytes, $section + 16)) { $section += 40 }
$loadFlags = [BitConverter]::ToUInt16($exeBytes, $config - [BitConverter]::ToUInt32($exeBytes, $section + 12) + [BitConverter]::ToUInt32($exeBytes, $section + 20) + 0x4e)
if ($loadFlags -ne 0x800) { throw 'The exe would load DLLs from its own folder.' }

# --- Package --------------------------------------------------------------------------------
New-Item -ItemType Directory -Force $outDir | Out-Null
Get-ChildItem $outDir -Filter "DntRequest-$tag-*" | Remove-Item -Recurse -Force
$portable = Join-Path $outDir "DntRequest-$tag-portable.exe"
$zip = Join-Path $outDir "DntRequest-$tag-windows-x64.zip"
$stage = Join-Path $outDir "DntRequest-$tag-windows-x64"
New-Item -ItemType Directory $stage | Out-Null
Copy-Item $builtExe $stage
Copy-Item (Join-Path $texts 'zip-readme.txt') (Join-Path $stage 'README.txt')
Copy-Item (Join-Path $root 'LICENSE') (Join-Path $stage 'LICENSE.txt')
Copy-Item (Join-Path $texts 'THIRD-PARTY-NOTICES.txt') $stage
& (Join-Path $PSScriptRoot 'check-release-leaks.ps1') -Path @(Get-ChildItem $stage -File | ForEach-Object FullName)
Copy-Item $builtExe $portable
Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zip
Remove-Item -Recurse -Force $stage

# "<HEX>  <file name>\n", ASCII, LF only: what `parse_checksum` of the app accepts (nothing else) and `sha256sum -c` reads.
foreach ($file in @($portable, $zip)) {
    $hash = (Get-FileHash $file -Algorithm SHA256).Hash
    [IO.File]::WriteAllText("$file.sha256", "$hash  $(Split-Path $file -Leaf)`n", [Text.Encoding]::ASCII)
}
Get-ChildItem $outDir -File -Filter "DntRequest-$tag-*" | Format-Table Name, Length -AutoSize | Out-Host
Write-Host "Packaged $tag in $outDir"
