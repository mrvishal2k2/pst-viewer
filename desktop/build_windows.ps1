# Build the Windows desktop app. Run from a Windows checkout with Node.js installed.
$ErrorActionPreference = "Stop"

$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

$Python = ".\.venv\Scripts\python.exe"
if (-not (Test-Path $Python)) {
    if (Get-Command py -ErrorAction SilentlyContinue) {
        py -3.12 -m venv .venv
    } else {
        python -m venv .venv
    }
}

& $Python -m pip install --upgrade pip
& $Python -m pip install -r backend\requirements.txt -r desktop\requirements.txt
npm ci --prefix frontend --include=dev
npm --prefix frontend run build
& $Python -m PyInstaller --clean --noconfirm desktop\pst_viewer.spec

if (Test-Path "dist\PST-Viewer-windows.zip") {
    Remove-Item "dist\PST-Viewer-windows.zip" -Force
}
Compress-Archive -Path "dist\PST Viewer" -DestinationPath "dist\PST-Viewer-windows.zip"

$Iscc = Get-Command iscc -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source
if (-not $Iscc) {
    $Candidate = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
    if (Test-Path $Candidate) { $Iscc = $Candidate }
}
if ($Iscc) {
    & $Iscc desktop\installer_windows.iss
}

Write-Host ""
Write-Host "Built: dist\PST Viewer\PST Viewer.exe"
Write-Host "Built: dist\PST-Viewer-windows.zip"
if ($Iscc) {
    Write-Host "Built: dist\PST-Viewer-windows-setup.exe"
}
