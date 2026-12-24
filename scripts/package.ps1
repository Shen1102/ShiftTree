# Builds what a release holds, into target\package: the installer, a zip that needs no
# installing, and their SHA-256 checksums.
#   . .\scripts\env.ps1; & .\scripts\package.ps1
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
function Invoke-Step([string]$What, [scriptblock]$Do) {
    & $Do
    if ($LASTEXITCODE -ne 0) { throw "$What failed ($LASTEXITCODE)" }
}

Push-Location (Join-Path $root 'app')
try {
    Invoke-Step 'Building the installer' { pnpm tauri build --config src-tauri/tauri.installer.json }
    Invoke-Step 'Building the command-line tool' { cargo build --release -p shifttree-cli }
    $meta = cargo metadata --no-deps --format-version 1 | ConvertFrom-Json
} finally { Pop-Location }

$version = ($meta.packages | Where-Object name -eq 'shifttree').version
$release = Join-Path $meta.target_directory 'release'
$out = Join-Path $meta.target_directory 'package'
if (Test-Path $out) { Remove-Item $out -Recurse -Force }
$folder = Join-Path $out "ShiftTree-$version"
New-Item -ItemType Directory $folder | Out-Null

Copy-Item (Join-Path $release "bundle\nsis\ShiftTree_${version}_x64-setup.exe") (Join-Path $out "ShiftTree-$version-setup.exe")
foreach ($exe in 'shifttree.exe', 'shifttree-scan.exe', 'shifttree-cli.exe') { Copy-Item (Join-Path $release $exe) $folder }
foreach ($f in 'LICENSE-MIT', 'LICENSE-APACHE') { Copy-Item (Join-Path $root $f) $folder }
Compress-Archive $folder (Join-Path $out "ShiftTree-$version-no-install.zip")
Remove-Item $folder -Recurse -Force

$sums = Get-ChildItem $out -File | ForEach-Object { "$((Get-FileHash $_.FullName).Hash.ToLower())  $($_.Name)" }
[IO.File]::WriteAllLines((Join-Path $out 'SHA256SUMS.txt'), [string[]]$sums)
Get-ChildItem $out | Select-Object Name, Length
