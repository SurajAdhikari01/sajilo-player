# Signs a Windows executable with the certificate in the WINDOWS_CERTIFICATE
# (base64 .pfx) and WINDOWS_CERTIFICATE_PASSWORD environment variables.
# The release workflow calls it only when WINDOWS_SIGNING is 'true'.
param([Parameter(Mandatory = $true)][string]$File)
$ErrorActionPreference = 'Stop'

if (-not $env:WINDOWS_CERTIFICATE) { throw 'WINDOWS_CERTIFICATE is not set' }
$pfx = Join-Path $env:RUNNER_TEMP 'sajilo-signing.pfx'
[IO.File]::WriteAllBytes($pfx, [Convert]::FromBase64String($env:WINDOWS_CERTIFICATE))
try {
    $signtool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" |
        Sort-Object FullName -Descending | Select-Object -First 1
    if (-not $signtool) { throw 'signtool.exe not found' }
    & $signtool.FullName sign /f $pfx /p $env:WINDOWS_CERTIFICATE_PASSWORD `
        /fd SHA256 /tr http://timestamp.digicert.com /td SHA256 /d Sajilo $File
    if ($LASTEXITCODE -ne 0) { throw "signing $File failed" }
} finally {
    Remove-Item $pfx -ErrorAction SilentlyContinue
}
