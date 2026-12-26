# Builds Tiyara from source, installs it for the current user and
# creates a Desktop shortcut. Run from this folder:
#   powershell -ExecutionPolicy Bypass -File .\build.ps1
$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath $PSScriptRoot

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    Write-Host 'Rust is not installed. Install it, open a new terminal, then run this script again:' -ForegroundColor Yellow
    Write-Host '  winget install Rustlang.Rustup'
    exit 1
}

cargo build --release --locked
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$folder = Join-Path $env:LOCALAPPDATA 'Programs\Tiyara'
New-Item -ItemType Directory -Force -Path $folder | Out-Null
$exe = Join-Path $folder 'tiyara.exe'
# A running copy would lock the file: close Tiyara before updating.
Copy-Item -Force -LiteralPath 'target\release\tiyara.exe' -Destination $exe

$link = Join-Path ([Environment]::GetFolderPath('Desktop')) 'Tiyara.lnk'
$shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut($link)
$shortcut.TargetPath = $exe
$shortcut.WorkingDirectory = $folder
$shortcut.IconLocation = $exe
$shortcut.Save()
Write-Host "Installed: $exe" -ForegroundColor Green
Write-Host "Shortcut:  $link"
