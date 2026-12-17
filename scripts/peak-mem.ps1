# Runs a command and reports wall time and peak memory (peak working set, sampled every 50 ms).
#   & .\scripts\peak-mem.ps1 .\target\release\examples\walk.exe D:\
param([Parameter(Mandatory)][string]$Exe, [Parameter(ValueFromRemainingArguments)][string[]]$Rest)
$sw = [Diagnostics.Stopwatch]::StartNew()
$p = Start-Process -FilePath $Exe -ArgumentList $Rest -NoNewWindow -PassThru
$peak = 0
while (-not $p.HasExited) {
    try { $p.Refresh(); if ($p.PeakWorkingSet64 -gt $peak) { $peak = $p.PeakWorkingSet64 } } catch {}
    Start-Sleep -Milliseconds 50
}
$sw.Stop()
"{0}: {1:N1} s, peak memory {2:N0} MB" -f (Split-Path $Exe -Leaf), $sw.Elapsed.TotalSeconds, ($peak / 1MB)
