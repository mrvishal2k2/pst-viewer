# Sign the Windows build with an Authenticode certificate.
# Requires the Windows SDK (signtool.exe) and a .pfx file.
param(
    [string]$CertificatePath = $env:WINDOWS_CERTIFICATE_PATH,
    [string]$Password = $env:WINDOWS_CERTIFICATE_PASSWORD,
    [string]$TimestampUrl = "http://timestamp.digicert.com"
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

if (-not $CertificatePath -or -not (Test-Path $CertificatePath)) {
    throw "Set WINDOWS_CERTIFICATE_PATH to a .pfx certificate."
}
if (-not $Password) {
    throw "Set WINDOWS_CERTIFICATE_PASSWORD."
}
$Exe = "dist\PST Viewer\PST Viewer.exe"
if (-not (Test-Path $Exe)) {
    throw "Build first: .\desktop\build_windows.ps1"
}

$SignTool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" -ErrorAction SilentlyContinue |
    Sort-Object FullName -Descending |
    Select-Object -First 1 -ExpandProperty FullName
if (-not $SignTool) {
    throw "signtool.exe not found. Install the Windows 10/11 SDK."
}

& $SignTool sign /fd SHA256 /td SHA256 /tr $TimestampUrl /f $CertificatePath /p $Password $Exe
& $SignTool verify /pa $Exe
Write-Host "Signed: $Exe"
