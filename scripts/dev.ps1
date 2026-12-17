# Starts the ShiftTree app in development mode (hot reload for the UI).
#   & .\scripts\dev.ps1
. "$PSScriptRoot\env.ps1"
Set-Location (Join-Path (Split-Path $PSScriptRoot) 'app')
pnpm tauri dev
