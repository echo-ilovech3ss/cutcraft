param(
    [switch]$Dev
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot

Write-Host "Starting CutCraft Rust Engine..." -ForegroundColor Cyan

if ($Dev) {
    Start-Process powershell -ArgumentList "-NoExit", "-Command", "cd '$Root\frontend'; bun run dev"
    Push-Location "$Root\backend"
    $env:CUTCRAFT_ROOT = $Root
    cargo run
    Pop-Location
} else {
    if (-not (Test-Path "$Root\frontend\dist\index.html")) {
        Write-Host "Building frontend..." -ForegroundColor Yellow
        Push-Location "$Root\frontend"
        bun install
        bun run build
        Pop-Location
    }
    Push-Location "$Root\backend"
    $env:CUTCRAFT_ROOT = $Root
    Write-Host "Opening http://127.0.0.1:8420 ..." -ForegroundColor Green
    Start-Process "http://127.0.0.1:8420"
    cargo run --release
    Pop-Location
}
