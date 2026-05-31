param(
    [int]$BackendPort = 3000,
    [int]$FrontendPort = 5173
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $MyInvocation.MyCommand.Path
$BackendDir = Join-Path $Root "backend"
$FrontendDir = Join-Path $Root "frontend"

function Stop-PortOwner {
    param([int]$Port)

    $connections = Get-NetTCPConnection -LocalPort $Port -ErrorAction SilentlyContinue |
        Where-Object { $_.OwningProcess -and $_.OwningProcess -ne 0 }

    $processIds = $connections | Select-Object -ExpandProperty OwningProcess -Unique
    foreach ($processId in $processIds) {
        $process = Get-Process -Id $processId -ErrorAction SilentlyContinue
        if ($process) {
            Write-Host "Stopping process $($process.ProcessName) ($processId) on port $Port"
            Stop-Process -Id $processId -Force
        }
    }
}

function Start-DevServer {
    param(
        [string]$Title,
        [string]$WorkingDirectory,
        [string]$Command
    )

    $escapedTitle = $Title.Replace("'", "''")
    $escapedDirectory = $WorkingDirectory.Replace("'", "''")
    $escapedCommand = $Command.Replace("'", "''")
    $launchCommand = "[Console]::Title = '$escapedTitle'; Set-Location '$escapedDirectory'; $escapedCommand"

    Start-Process powershell.exe -ArgumentList @(
        "-NoExit",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        $launchCommand
    )
}

Write-Host "Stopping old Spend Analyser dev servers..."
Stop-PortOwner -Port $BackendPort
Stop-PortOwner -Port $FrontendPort

Write-Host "Starting backend on http://127.0.0.1:$BackendPort"
Start-DevServer `
    -Title "Spend Analyser Backend" `
    -WorkingDirectory $BackendDir `
    -Command '$env:DATABASE_URL = "sqlite:spend_analyser.db"; cargo run'

Write-Host "Starting frontend on http://127.0.0.1:$FrontendPort"
Start-DevServer `
    -Title "Spend Analyser Frontend" `
    -WorkingDirectory $FrontendDir `
    -Command 'npm run dev'

Write-Host "Spend Analyser is starting. Open http://127.0.0.1:$FrontendPort"
