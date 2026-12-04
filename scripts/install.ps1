# Builds Chronos from source and installs it for the current user. No admin rights needed.
# (If you downloaded chronos.exe you don't need this: run it and choose "Install".)
#   -Startup   also start Chronos when you sign in
param([switch]$Startup)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$built = Join-Path $root 'target\release\chronos.exe'

if (Get-Command cargo -ErrorAction SilentlyContinue) {
    Write-Host 'Building...'
    # built from the project folder so that .cargo\config.toml applies
    Push-Location $root
    try { cargo build --release } finally { Pop-Location }
    if ($LASTEXITCODE -ne 0) { throw 'The build failed.' }
}
if (-not (Test-Path $built)) { throw "Nothing to install: $built does not exist. Install Rust and run this again." }

# The program is a window app, so wait for it explicitly.
$setup = Start-Process -FilePath $built -ArgumentList '--install', '--quiet', '--no-start' -PassThru
$null = $setup.Handle
$setup.WaitForExit()
if ($setup.ExitCode -ne 0) { throw 'Installation failed.' }

$dest = Join-Path $env:LOCALAPPDATA 'Programs\ChronosLauncher'
$exe = Join-Path $dest 'chronos.exe'
if ($Startup) {
    Set-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name ChronosLauncher -Value "`"$exe`" --background"
}
Start-Process -FilePath $exe -ArgumentList '--background' -WorkingDirectory $dest

Write-Host "Installed to $dest"
Write-Host 'Chronos is running in the tray. Press Alt+Space (hover the tray icon if another app uses it).'
if (-not $Startup) { Write-Host 'To start it at sign-in, turn on "Start with Windows" in its Settings tab.' }
