# Runs the Fast Scan checks that need admin rights (F3) and saves the output.
# From an ADMIN PowerShell:   & D:\ShiftTree\scripts\fast-scan-check.ps1
Set-Location $PSScriptRoot\..
. .\scripts\env.ps1 | Out-Null
$log = Join-Path (Get-Location) "target\fast-scan-check.log"
$me = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
$admin = $me.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
$lines = @("Fast Scan check, $(Get-Date -Format s)", "Running as admin: $admin")
if ($admin) {
    $lines += cargo test -q -p scan-ntfs --release --test live -- --ignored --nocapture --test-threads 1 2>&1 | ForEach-Object { "$_" }
} else {
    $lines += "Not an admin window. Right-click PowerShell, choose Run as administrator, and run this again."
}
$lines | ForEach-Object { Write-Host $_ }
[IO.File]::WriteAllLines($log, [string[]]$lines)
"Done. Output saved to $log"
