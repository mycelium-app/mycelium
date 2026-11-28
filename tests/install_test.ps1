param([Parameter(Mandatory = $true)][string]$Binary)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$work = Join-Path ([System.IO.Path]::GetTempPath()) ([System.Guid]::NewGuid())
$failures = 0

function Check([string]$name, [bool]$passed) {
    if ($passed) {
        Write-Host "ok   $name"
    } else {
        Write-Host "FAIL $name"
        $script:failures++
    }
}

function Install {
    & powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $root 'install.ps1') *> (Join-Path $work 'install.log')

    $LASTEXITCODE
}

function Describe-Task([string]$name) {
    $task = Get-ScheduledTask -TaskName $name -ErrorAction SilentlyContinue

    if ($task) { "$($task.Actions[0].Arguments)" } else { 'none' }
}

New-Item -ItemType Directory -Path $work | Out-Null
$realTask = Describe-Task 'Mycelium node'

$env:MYCELIUM_TASK_NAME = "Mycelium install test $([System.Guid]::NewGuid())"
$env:MYCELIUM_INSTALL_DIR = Join-Path $work 'bin'
$env:MYCELIUM_NODE_CONFIG = Join-Path $work 'config\node.toml'
$env:MYCELIUM_BINARY = $Binary
$installed = Join-Path $env:MYCELIUM_INSTALL_DIR 'mycelium.exe'

try {
    Check 'a fresh install succeeds' ((Install) -eq 0)
    Check 'the binary is installed in the folder asked for' (Test-Path -PathType Leaf $installed)

    $running = Start-Process -PassThru -WindowStyle Hidden -FilePath $installed -ArgumentList 'keeper-child', '--', 'ping', '-n', '600', '127.0.0.1'
    Start-Sleep -Seconds 2

    Check 'installing over a binary that is running succeeds' ((Install) -eq 0)
    Check 'the new binary is in place' (Test-Path -PathType Leaf $installed)
    Check 'no copy of the new binary is left behind' (-not (Test-Path "$installed.new"))
    Check 'the real Mycelium node task is untouched' ((Describe-Task 'Mycelium node') -eq $realTask)
    Check 'no task is made for a node that has not joined' ((Describe-Task $env:MYCELIUM_TASK_NAME) -eq 'none')

    if (-not $running.HasExited) { Stop-Process -Id $running.Id -Force }
} finally {
    Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$work*" } | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Seconds 1
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}

if ($failures -gt 0) {
    Write-Host "$failures failed"
    exit 1
}

Write-Host 'all passed'
