param([string]$ControlPlane = $env:MYCELIUM_CONTROL_PLANE)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$releases = if ($env:MYCELIUM_RELEASES) { $env:MYCELIUM_RELEASES } else { 'https://github.com/mycelium-app/mycelium/releases/download' }
$latest = if ($env:MYCELIUM_LATEST) { $env:MYCELIUM_LATEST } else { 'https://github.com/mycelium-app/mycelium/releases/latest/download/latest' }
$asset = 'mycelium-windows-arm64.exe'
$taskName = if ($env:MYCELIUM_TASK_NAME) { $env:MYCELIUM_TASK_NAME } else { 'Mycelium node' }
$serviceName = 'MyceliumNode'

function Fail([string]$message) {
    throw "mycelium install: $message"
}

function Quote([string]$value) {
    "'" + $value.Replace("'", "''") + "'"
}

if ($env:OS -ne 'Windows_NT') {
    Fail 'this installer is for Windows. On Linux and macOS use install.sh.'
}

$arch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture
if ("$arch" -ne 'Arm64') {
    Fail "unsupported architecture $arch. Published Windows builds are for ARM64."
}

$binDir = if ($env:MYCELIUM_INSTALL_DIR) { $env:MYCELIUM_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA 'Programs\Mycelium' }
$binary = Join-Path $binDir 'mycelium.exe'
$runner = Join-Path $binDir 'node.ps1'
$nodeConfig = if ($env:MYCELIUM_NODE_CONFIG) { $env:MYCELIUM_NODE_CONFIG } else { Join-Path $env:APPDATA 'mycelium\node.toml' }

function Stop-Node {
    $processes = Get-CimInstance Win32_Process -Filter "Name = 'powershell.exe' or Name = 'mycelium.exe'"
    $runners = $processes | Where-Object { $_.CommandLine -and $_.CommandLine.Contains($runner) }
    $nodes = $processes | Where-Object { $_.ExecutablePath -eq $binary -and $_.CommandLine -match '\snode\s+run(\s|$)' }

    foreach ($process in @($runners) + @($nodes)) {
        Stop-Process -Id $process.ProcessId -Force -ErrorAction SilentlyContinue
    }
}

function Install-Binary {
    New-Item -ItemType Directory -Force -Path $binDir | Out-Null
    $tmp = Join-Path ([System.IO.Path]::GetTempPath()) ([System.Guid]::NewGuid())
    New-Item -ItemType Directory -Path $tmp | Out-Null

    try {
        if ($env:MYCELIUM_BINARY) {
            if (-not (Test-Path -PathType Leaf $env:MYCELIUM_BINARY)) {
                Fail "MYCELIUM_BINARY points at $env:MYCELIUM_BINARY, which is not a file."
            }

            $source = $env:MYCELIUM_BINARY
        } else {
            try { $tag = (Invoke-RestMethod -UseBasicParsing $latest).Trim() } catch { Fail "could not read $latest. Check your network connection." }
            $source = Join-Path $tmp $asset
            try { Invoke-WebRequest -UseBasicParsing -OutFile $source "$releases/$tag/$asset" } catch { Fail "could not download $releases/$tag/$asset. There may be no Windows build in $tag." }
            try { $checksum = Invoke-RestMethod -UseBasicParsing "$releases/$tag/$asset.sha256" } catch { Fail "could not download the checksum for $asset." }
            $expected = ("$checksum".Trim() -split '\s+')[0].ToLowerInvariant()
            $actual = (Get-FileHash -Algorithm SHA256 $source).Hash.ToLowerInvariant()
            if ($expected -ne $actual) {
                Fail "checksum mismatch for $asset. Nothing was installed."
            }
        }

        if (Test-NodeService) {
            Stop-Service -Name $serviceName -ErrorAction SilentlyContinue
        }

        Stop-Node
        Copy-Item -Force $source "$binary.new"
        if (Test-Path -PathType Leaf $binary) {
            Move-Item -Force $binary "$binary.old-$([DateTime]::UtcNow.Ticks)"
        }
        Move-Item -Force "$binary.new" $binary
        Get-ChildItem -Path $binDir -Filter 'mycelium.exe.old*' | Remove-Item -Force -ErrorAction SilentlyContinue
    } finally {
        Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
    }
}

function Runner-Environment {
    $lines = @("`$env:MYCELIUM_NODE_CONFIG = $(Quote $nodeConfig)", "`$env:MYCELIUM_SUPERVISED = '1'")
    foreach ($name in 'MYCELIUM_CLAUDE_ACP', 'MYCELIUM_CODEX_ACP', 'MYCELIUM_VIBE_ACP') {
        $value = [System.Environment]::GetEnvironmentVariable($name)
        if ($value) {
            $lines += "`$env:$name = $(Quote $value)"
        }
    }

    $lines
}

function Write-Runner {
    $lines = @(Runner-Environment)
    $lines += "while (`$true) { & $(Quote $binary) node run; Start-Sleep -Seconds 3 }"
    Set-Content -Encoding UTF8 -Path $runner -Value $lines
}

function Join-IfNeeded {
    if (Test-Path -PathType Leaf $nodeConfig) {
        return $true
    }

    if (-not $ControlPlane) {
        Write-Host "Installed. Join a control plane with: `$env:MYCELIUM_NODE_CONFIG = $(Quote $nodeConfig); & $(Quote $binary) node join <control plane url>"
        return $false
    }

    $env:MYCELIUM_NODE_CONFIG = $nodeConfig
    & $binary node join $ControlPlane | Out-Host
    if ($LASTEXITCODE -ne 0) {
        Fail 'the node did not join. Run the installer again to retry.'
    }

    return $true
}

function Start-Node {
    $user = [System.Security.Principal.WindowsIdentity]::GetCurrent().Name
    $action = New-ScheduledTaskAction -Execute 'powershell.exe' -Argument "-NoProfile -NonInteractive -WindowStyle Hidden -ExecutionPolicy Bypass -File `"$runner`""
    $trigger = New-ScheduledTaskTrigger -AtLogOn -User $user
    $principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Limited
    $settings = New-ScheduledTaskSettingsSet -ExecutionTimeLimit ([TimeSpan]::Zero) -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -RestartCount 999 -RestartInterval (New-TimeSpan -Minutes 1) -MultipleInstances IgnoreNew
    Register-ScheduledTask -Force -TaskName $taskName -Description $taskName -Action $action -Trigger $trigger -Principal $principal -Settings $settings | Out-Null
    Start-ScheduledTask -TaskName $taskName
}

function Test-NodeService {
    [bool](Get-Service -Name $serviceName -ErrorAction SilentlyContinue)
}

function Read-ServiceChoice {
    if ($env:MYCELIUM_SERVICE) {
        return $env:MYCELIUM_SERVICE.ToLowerInvariant()
    }

    if (-not [Environment]::UserInteractive -or [Console]::IsInputRedirected) {
        return 'no'
    }

    Write-Host 'The node can run as a Windows service, so it keeps running when nobody is signed in. Setting it up asks for administrator rights.'
    $answer = Read-Host 'Type L to run it as LocalService, A to run it as your account (it asks for your Windows password), or press Enter to start it when you sign in'
    switch -Regex ($answer.Trim()) {
        '^[Ll]' { return 'localservice' }
        '^[Aa]' { return 'account' }
        default { return 'no' }
    }
}

function Install-NodeService([string]$choice) {
    $command = "& $(Quote $binary) node service install"
    if ($choice -eq 'account') {
        $command += " --account $(Quote ([System.Security.Principal.WindowsIdentity]::GetCurrent().Name))"
    }

    $script = Join-Path $binDir 'service.ps1'
    Set-Content -Encoding UTF8 -Path $script -Value (@(Runner-Environment) + $command + 'exit $LASTEXITCODE')
    $process = Start-Process -FilePath 'powershell.exe' -ArgumentList "-NoProfile -ExecutionPolicy Bypass -File `"$script`"" -Verb RunAs -Wait -PassThru
    Remove-Item -Force $script -ErrorAction SilentlyContinue

    return $process.ExitCode -eq 0
}

Install-Binary
Write-Runner
if (Join-IfNeeded) {
    if (Test-NodeService) {
        if ((Get-Service -Name $serviceName).Status -ne 'Running') {
            try { Start-Service -Name $serviceName } catch { Fail "the node service did not start. Start it from an administrator PowerShell with: Start-Service $serviceName" }
        }

        Write-Host 'Mycelium node service is running.'
        return
    }

    $choice = Read-ServiceChoice
    if ($choice -in 'localservice', 'account') {
        if (Install-NodeService $choice) {
            Write-Host 'Mycelium node is running as a Windows service.'
            return
        }

        Write-Host 'The service was not set up. The node starts when you sign in instead.'
    }

    Start-Node
    Write-Host 'Mycelium node is running.'
}
