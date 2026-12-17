# Compares a Walk Scan and a Fast Scan of one drive, folder by folder. Needs admin.
# From an ADMIN PowerShell:   & D:\ShiftTree\scripts\fast-scan-compare.ps1 C:\
param([string]$Drive = "C:\")
Set-Location $PSScriptRoot\..
. .\scripts\env.ps1 | Out-Null
$log = Join-Path (Get-Location) "target\fast-scan-compare.log"
$me = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
$admin = $me.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
$lines = @("Fast/Walk comparison of $Drive, $(Get-Date -Format s)", "Running as admin: $admin")
if ($admin) {
    cargo build -q -p scan-ntfs --release --example compare_drive 2>$null
    $lines += & .\target\release\examples\compare_drive.exe $Drive 2>&1 | ForEach-Object { "$_" }
} else {
    $lines += "Not an admin window. Right-click PowerShell, choose Run as administrator, and run this again."
}
$lines | Select-Object -First 40 | ForEach-Object { Write-Host $_ }
[IO.File]::WriteAllLines($log, [string[]]$lines)
"Done. Full output saved to $log"
