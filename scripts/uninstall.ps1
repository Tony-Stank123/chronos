# Removes Chronos for the current user. You can also use Windows Settings > Apps > Installed apps.
#   -Data   also delete the search index and settings
param([switch]$Data)

$ErrorActionPreference = 'Stop'
$exe = Join-Path $env:LOCALAPPDATA 'Programs\ChronosLauncher\chronos.exe'
if (-not (Test-Path $exe)) {
    Write-Host 'Chronos is not installed.'
    return
}
$flags = @('--uninstall', '--quiet')
if ($Data) { $flags += '--data' }
$removal = Start-Process -FilePath $exe -ArgumentList $flags -PassThru
$removal.WaitForExit()
Write-Host 'Chronos has been removed.'
