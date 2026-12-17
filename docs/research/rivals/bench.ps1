# Benchmarks disk analyzers on one folder or drive: 1 warm-up run, then N timed warm runs per tool.
# Records wall time, peak working set and peak private bytes (sampled every 20 ms), plus each
# tool's own entry count and size total parsed from its output.
#
#   powershell -ExecutionPolicy Bypass -File docs\research\rivals\bench.ps1 -Target 'D:\' -Tools walk,dua,gdu
#
# Non-elevated only. Raw output goes to $OutDir (on D:, never C:).
param(
    [string]$Target = 'D:\',
    [string[]]$Tools = @('walk', 'dua', 'gdu', 'disktree', 'edirstat'),
    [int]$Runs = 3,
    [string]$OutDir = 'D:\dev\research\bench-out'
)
$ErrorActionPreference = 'Stop'
$Tools = $Tools | ForEach-Object { $_ -split ',' } | Where-Object { $_ }  # -File passes 'a,b' as one string
New-Item -ItemType Directory -Force $OutDir | Out-Null
$bin = 'D:\dev\research\bin'

$defs = [ordered]@{
    walk     = @{ exe = 'D:\ShiftTree\target\release\examples\walk.exe'; args = @($Target) }
    dua      = @{ exe = "$bin\dua-3.1.1\dua-v3.1.1-x86_64-pc-windows-msvc\dua.exe"; args = @('-f', 'bytes', 'aggregate', '--stats', $Target) }
    gdu      = @{ exe = "$bin\gdu-6.0.0\gdu_windows_amd64.exe"; args = @('-n', '-p', '-C', '--no-prefix', $Target) }
    disktree = @{ exe = 'D:\dev\research\disktree\target\release\disktree-cli.exe'; args = @('--json', '--mode', 'memory', '--fresh', '--depth', '0', $Target) }
    edirstat = @{ exe = 'D:\dev\research\edirstat\target\release\edirstat.exe'; args = @($Target, '--benchmark') }
    # Same scan, but export only the top level: separates scan time from the cost of writing ~4M CSV rows.
}

function Invoke-Measured($name, $def, $tag) {
    $psi = New-Object Diagnostics.ProcessStartInfo
    $psi.FileName = $def.exe
    $psi.Arguments = ($def.args | ForEach-Object {
            # Paths with spaces are not supported (a quoted trailing backslash parses differently per tool).
            $_
        }) -join ' '
    $psi.UseShellExecute = $false
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.CreateNoWindow = $true
    $sw = [Diagnostics.Stopwatch]::StartNew()
    $p = [Diagnostics.Process]::Start($psi)
    $outTask = $p.StandardOutput.ReadToEndAsync()
    $errTask = $p.StandardError.ReadToEndAsync()
    $peakWs = 0L; $peakPriv = 0L
    while (-not $p.HasExited) {
        try {
            $p.Refresh()
            if ($p.PeakWorkingSet64 -gt $peakWs) { $peakWs = $p.PeakWorkingSet64 }
            if ($p.PeakPagedMemorySize64 -gt $peakPriv) { $peakPriv = $p.PeakPagedMemorySize64 }
        } catch {}
        Start-Sleep -Milliseconds 20
    }
    $p.WaitForExit()
    $sw.Stop()
    $out = $outTask.Result; $err = $errTask.Result
    Set-Content -Encoding utf8 (Join-Path $OutDir "$name-$tag.out.txt") ($out + "`n--- stderr ---`n" + $err)
    [pscustomobject]@{
        tool = $name; run = $tag; seconds = [math]::Round($sw.Elapsed.TotalSeconds, 2); exit = $p.ExitCode
        peak_ws_mb = [math]::Round($peakWs / 1MB); peak_private_mb = [math]::Round($peakPriv / 1MB)
        out = $out; err = $err
    }
}

function Get-Totals($name, $r) {
    $o = $r.out; $e = $r.err
    switch ($name) {
        'walk' {
            $m = [regex]::Match($o, '(\d+) entries, (\d+) files'); $s = [regex]::Match($o, 'size on disk ([\d.]+) GiB, logical ([\d.]+) GiB')
            return @{ entries = [long]$m.Groups[1].Value; on_disk_gib = [double]$s.Groups[1].Value; logical_gib = [double]$s.Groups[2].Value }
        }
        'dua' {
            $m = [regex]::Match($e, 'entries_traversed: (\d+)'); $s = [regex]::Match($o, '(\d+) b total')
            if (-not $s.Success) { $s = [regex]::Match($o.TrimStart([char]0xFEFF), '^\s*(\d+) b', 'Multiline') }
            return @{ entries = [long]$m.Groups[1].Value; on_disk_gib = [math]::Round([double]$s.Groups[1].Value / 1GB, 2) }
        }
        'gdu' {
            $items = 1L; $bytes = 0L
            # Lines: optional flag char, usage bytes, item count (k/M-suffixed, so approximate), name.
            foreach ($line in ($o -split "`n")) {
                $m = [regex]::Match($line.TrimStart([char]0xFEFF), '^.?\s*(\d+)\s+([\d.]+)([kM]?)\s+\S')
                if ($m.Success) {
                    $mult = @{ '' = 1; 'k' = 1000; 'M' = 1000000 }[$m.Groups[3].Value]
                    $bytes += [long]$m.Groups[1].Value; $items += [long]([double]$m.Groups[2].Value * $mult)
                }
            }
            return @{ entries = $items; on_disk_gib = [math]::Round($bytes / 1GB, 2); note = 'gdu Usage = Logical Size on Windows; count approx (k/M rounding)' }
        }
        'disktree' {
            $j = $o | ConvertFrom-Json
            return @{ entries = [long]$j.stats.files + [long]$j.stats.dirs; on_disk_gib = [math]::Round($j.stats.allocated_bytes / 1GB, 2); logical_gib = [math]::Round($j.stats.apparent_bytes / 1GB, 2); errors = $j.stats.errors }
        }
        'edirstat' {
            $d = [regex]::Match($o, 'Directories scanned: (\d+)'); $f = [regex]::Match($o, 'Files scanned: (\d+)'); $b = [regex]::Match($o, 'Total bytes: (\d+)')
            return @{ entries = [long]$d.Groups[1].Value + [long]$f.Groups[1].Value; logical_gib = [math]::Round([double]$b.Groups[1].Value / 1GB, 2); note = 'eDirStat size = Logical Size' }
        }
    }
}

$results = @()
foreach ($name in $Tools) {
    $def = $defs[$name]
    if (-not (Test-Path $def.exe)) { Write-Warning "$name missing: $($def.exe)"; continue }
    Write-Host "== $name warm-up"
    $w = Invoke-Measured $name $def 'warm'
    Write-Host ("   {0}s exit {1}" -f $w.seconds, $w.exit)
    for ($i = 1; $i -le $Runs; $i++) {
        $r = Invoke-Measured $name $def "run$i"
        $t = Get-Totals $name $r
        $row = [pscustomobject]@{ tool = $name; run = $i; seconds = $r.seconds; exit = $r.exit; peak_ws_mb = $r.peak_ws_mb; peak_private_mb = $r.peak_private_mb
            entries = $t.entries; on_disk_gib = $t.on_disk_gib; logical_gib = $t.logical_gib; extra = (($t.GetEnumerator() | Where-Object { $_.Key -notin 'entries', 'on_disk_gib', 'logical_gib' } | ForEach-Object { "$($_.Key)=$($_.Value)" }) -join '; ') }
        Write-Host ("   run {0}: {1}s, {2} MB WS, {3} entries" -f $i, $row.seconds, $row.peak_ws_mb, $row.entries)
        $results += $row
    }
}
$csv = Join-Path $OutDir ("results-{0:yyyyMMdd-HHmmss}.csv" -f (Get-Date))
$results | Export-Csv -NoTypeInformation -Encoding utf8 $csv
$results | Format-Table -AutoSize | Out-String -Width 220
"results: $csv"
