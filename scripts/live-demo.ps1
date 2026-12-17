# Runs the test suites with each test name shown, then real Walk Scans you can watch.
#   & .\scripts\live-demo.ps1            # scans C:\Windows and D:\
#   & .\scripts\live-demo.ps1 D:\Games   # scans the folders you name
param([string[]]$Folders = @('C:\Windows', 'D:\'))

. "$PSScriptRoot\env.ps1"
Set-Location (Split-Path $PSScriptRoot)

Write-Host "`n=== Tests: shifttree-core + scan-walk ===" -ForegroundColor Cyan
cargo test -p shifttree-core -p scan-walk -- --test-threads=1 --format=pretty

Write-Host "`n=== Building the Walk Scan (release) ===" -ForegroundColor Cyan
cargo build --release -q -p scan-walk --example walk

foreach ($f in $Folders) {
    Write-Host "`n=== Walk Scan: $f ===" -ForegroundColor Cyan
    & .\target\release\examples\walk.exe $f
}
