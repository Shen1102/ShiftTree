# Dot-source in a PowerShell session to use ShiftTree's toolchain (all on D:):
#   . .\scripts\env.ps1
# Changes this session only; your system Node is untouched.
$env:RUSTUP_HOME = 'D:\dev\.rustup'
$env:CARGO_HOME  = 'D:\dev\.cargo'
$env:Path = "D:\dev\node-v26.15.0-win-x64;D:\dev\npm-global;D:\dev\.cargo\bin;$env:Path"
Write-Host "ShiftTree env: node $(node --version), pnpm $(pnpm --version), $(cargo --version)"
