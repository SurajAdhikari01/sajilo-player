# Installs or updates Sajilo on Windows from the latest GitHub release:
#
#   irm https://raw.githubusercontent.com/SurajAdhikari01/sajilo-player/main/scripts/install.ps1 | iex
#
# A file PowerShell downloads carries no "from the internet" mark, so neither
# the browser's "Keep anyway" step nor SmartScreen's "Run anyway" appears.
$ErrorActionPreference = 'Stop'
$repo = 'SurajAdhikari01/sajilo-player'

$release = Invoke-RestMethod "https://api.github.com/repos/$repo/releases/latest"
$asset = $release.assets | Where-Object { $_.name -like 'Sajilo-Setup-*.exe' } | Select-Object -First 1
if (-not $asset) {
    Write-Host "The latest release has no Windows installer yet: https://github.com/$repo/releases"
    exit 1
}

$setup = Join-Path $env:TEMP $asset.name
Write-Host "Downloading $($asset.name)..."
Invoke-WebRequest $asset.browser_download_url -OutFile $setup -UseBasicParsing

Write-Host 'Installing (per user, no admin needed)...'
Start-Process $setup -ArgumentList '/SILENT', '/NORESTART' -Wait
Remove-Item $setup -ErrorAction SilentlyContinue
Write-Host 'Sajilo is installed. Find it in the Start menu.'
