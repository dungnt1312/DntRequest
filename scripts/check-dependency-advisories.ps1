param(
    # Another address only to try what happens without a network.
    [string]$Api = 'https://api.osv.dev/v1'
)
# Asks the public advisory database OSV about the crates in Cargo.lock. Only names and versions of crates from crates.io
# are sent, never those of this repository. Changes nothing.
#   exit 0  nothing that matters    exit 1  a vulnerability in a crate of the Windows app    exit 2  could not check
# Notices ("unmaintained", "unsound"), and everything in crates the app does not contain, are information only.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

function Stop-Check([string]$why) {
    Write-Host "  Dependency advisories: NOT CHECKED. $why"
    exit 2
}

# --- What to ask about -----------------------------------------------------------------------
$lock = [IO.File]::ReadAllText((Join-Path $root 'Cargo.lock'))
$crates = @(foreach ($block in ($lock -split '(?m)^\[\[package\]\]\s*$' | Select-Object -Skip 1)) {
    if ($block -notmatch '(?m)^source = "registry\+https://(github\.com/rust-lang/crates\.io-index|index\.crates\.io/?)"') { continue }
    $name = [regex]::Match($block, '(?m)^name = "([^"]+)"').Groups[1].Value
    $version = [regex]::Match($block, '(?m)^version = "([^"]+)"').Groups[1].Value
    if ($name -and $version) { [pscustomobject]@{ Name = $name; Version = $version } }
})
if (-not $crates.Count) { Stop-Check 'No crates of crates.io in Cargo.lock.' }

Push-Location $root
try { $tree = @(& cargo tree --locked -p req-app --target x86_64-pc-windows-msvc -e normal --prefix none --format '{p}') } finally { Pop-Location }
if ($LASTEXITCODE -ne 0 -or -not $tree.Count) { Stop-Check "cargo tree failed (exit code $LASTEXITCODE)." }
$shipped = @{}
foreach ($line in $tree) { if ($line -match '^(\S+) v(\S+)') { $shipped["$($Matches[1]) $($Matches[2])"] = $true } }

# --- Ask -------------------------------------------------------------------------------------
$hits = @()      # one per crate and advisory
$advisories = @{}
try {
    for ($from = 0; $from -lt $crates.Count; $from += 500) {
        $part = @($crates[$from..([Math]::Min($from + 499, $crates.Count - 1))])
        $tokens = @{}
        do {
            $asked = @(for ($i = 0; $i -lt $part.Count; $i++) { if (-not $tokens.Count -or $tokens[$i]) { $i } })
            $queries = @(foreach ($i in $asked) {
                $query = @{ package = @{ name = $part[$i].Name; ecosystem = 'crates.io' }; version = $part[$i].Version }
                if ($tokens[$i]) { $query.page_token = $tokens[$i] }
                $query
            })
            $answer = Invoke-RestMethod -Method Post -Uri "$Api/querybatch" -ContentType 'application/json' -Body (@{ queries = $queries } | ConvertTo-Json -Depth 5) -TimeoutSec 60
            $results = @($answer.results)
            if ($results.Count -ne $asked.Count) { throw "the answer has $($results.Count) results for $($asked.Count) crates" }
            $tokens = @{}
            for ($n = 0; $n -lt $asked.Count; $n++) {
                foreach ($found in @($results[$n].vulns | Where-Object { $_ })) { $hits += [pscustomobject]@{ Crate = $part[$asked[$n]]; Id = $found.id } }
                if ($results[$n].next_page_token) { $tokens[$asked[$n]] = $results[$n].next_page_token }
            }
        } while ($tokens.Count)
    }
    foreach ($id in @($hits | ForEach-Object { $_.Id } | Sort-Object -Unique)) {
        $advisories[$id] = Invoke-RestMethod -Uri "$Api/vulns/$([uri]::EscapeDataString($id))" -TimeoutSec 60
    }
} catch {
    Stop-Check "No usable answer from ${Api}: $($_.Exception.Message)"
}

# --- Say -------------------------------------------------------------------------------------
# RustSec says so itself; the same advisory may be listed under a second number that does not.
function Get-Notice($advisory) {
    foreach ($affected in @($advisory.affected)) { if ($affected.database_specific.informational) { return $affected.database_specific.informational } }
}
$notices = @{}
foreach ($advisory in $advisories.Values) {
    $notice = Get-Notice $advisory
    if ($notice) { foreach ($id in @($advisory.id) + @($advisory.aliases)) { if ($id) { $notices[$id] = $notice } } }
}
$serious = 0
foreach ($hit in $hits | Sort-Object { $_.Crate.Name }, Id) {
    $advisory = $advisories[$hit.Id]
    if ($advisory.withdrawn) { continue }
    $crate = "$($hit.Crate.Name) $($hit.Crate.Version)"
    $kind = if ($notices[$hit.Id]) { "info ($($notices[$hit.Id]))" } elseif (-not $shipped[$crate]) { 'info (not in the Windows app)' } else { $serious++; 'VULNERABLE' }
    $summary = if ($advisory.summary) { $advisory.summary } else { "$($advisory.details)".Split("`n")[0] }
    Write-Host "  $kind  $crate  $($hit.Id)  $summary  https://osv.dev/vulnerability/$($hit.Id)"
}
Write-Host "  Dependency advisories: $($crates.Count) crates asked about, $serious vulnerabilities in the Windows app."
exit $(if ($serious) { 1 } else { 0 })
