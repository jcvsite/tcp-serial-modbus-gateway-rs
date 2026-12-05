#Requires -RunAsAdministrator
<#
.SYNOPSIS
  Register the TCP Serial Modbus Gateway as a Windows Scheduled Task that runs at startup
  (headless, auto-restart on failure), and allow its TCP ports through Windows Firewall.
  Prefer this over a fragile console .bat.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\Register-GatewayTask.ps1 -Exe C:\Gateway\tcp-serial-modbus-gateway.exe

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\Register-GatewayTask.ps1 -Unregister

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\Register-GatewayTask.ps1 -FirewallOnly

.NOTES
  Without -Exe, uses tcp-serial-modbus-gateway.exe next to this script or one folder up.
  The task runs it with --no-ui and the config.ini in the .exe's folder.

  Firewall: a task running as SYSTEM never gets the "Allow access?" prompt, so without a
  rule Windows silently blocks other PCs. This adds one inbound rule (group
  "TCP Serial Modbus Gateway") for this .exe only, TCP only, on the tcp_port values and
  health_http_port in config.ini, for all network types. Run it again (or with
  -FirewallOnly) after changing ports in config.ini. -NoFirewall skips the rule;
  -Unregister removes the task and the rule.
#>
param(
    [string]$TaskName = "TcpSerialModbusGateway",
    [string]$Exe = "",
    [switch]$Unregister,
    [switch]$NoFirewall,
    [switch]$FirewallOnly
)

$FirewallGroup = "TCP Serial Modbus Gateway"

# TCP ports from config.ini: tcp_port of each section and [gateway] health_http_port.
function Get-GatewayPorts([string]$ConfigPath) {
    $Ports = @()
    $Section = ""
    foreach ($Line in Get-Content -LiteralPath $ConfigPath) {
        $T = $Line.Trim()
        if ($T -match '^\[(.+)\]$') { $Section = $Matches[1].Trim().ToLower(); continue }
        if ($T -match '^(tcp_port|health_http_port)\s*[=:]\s*(\d+)\s*$') {
            $Key = $Matches[1].ToLower()
            $Port = [int]$Matches[2]
            if ($Port -lt 1 -or $Port -gt 65535) { continue }
            if (($Key -eq "tcp_port" -and $Section -like "serial_port_*") -or
                ($Key -eq "health_http_port" -and $Section -eq "gateway")) {
                $Ports += $Port
            }
        }
    }
    return $Ports | Sort-Object -Unique
}

function Remove-GatewayFirewallRules {
    Get-NetFirewallRule -Group $FirewallGroup -ErrorAction SilentlyContinue |
        Remove-NetFirewallRule -ErrorAction SilentlyContinue
}

function Set-GatewayFirewallRule([string]$ExePath, [string]$ConfigPath) {
    if (-not (Test-Path -LiteralPath $ConfigPath)) {
        Write-Warning "No $ConfigPath yet: firewall not changed. Start the gateway once (it writes a default config.ini), set the ports, then run this script again with -FirewallOnly."
        return
    }
    $Ports = @(Get-GatewayPorts $ConfigPath)
    Remove-GatewayFirewallRules
    if ($Ports.Count -eq 0) {
        Write-Warning "No tcp_port / health_http_port in $ConfigPath`: no firewall rule added."
        return
    }
    New-NetFirewallRule -DisplayName "$FirewallGroup (TCP in)" -Group $FirewallGroup `
        -Direction Inbound -Action Allow -Protocol TCP -LocalPort ($Ports | ForEach-Object { "$_" }) `
        -Program $ExePath -Profile Any `
        -Description "Inbound TCP for $ExePath on the ports in $ConfigPath. Created by Register-GatewayTask.ps1." | Out-Null
    Write-Host "Firewall: allowed inbound TCP $($Ports -join ', ') for $ExePath (all network types)."
}

if ($Unregister) {
    Unregister-ScheduledTask -TaskName $TaskName -Confirm:$false -ErrorAction SilentlyContinue
    Remove-GatewayFirewallRules
    Write-Host "Removed scheduled task '$TaskName' and firewall rule group '$FirewallGroup'."
    exit 0
}

if (-not $Exe) {
    foreach ($Dir in @($PSScriptRoot, (Split-Path -Parent $PSScriptRoot))) {
        $Candidate = Join-Path $Dir "tcp-serial-modbus-gateway.exe"
        if (Test-Path $Candidate) { $Exe = $Candidate; break }
    }
}
if (-not $Exe -or -not (Test-Path $Exe)) {
    Write-Error "tcp-serial-modbus-gateway.exe not found. Pass -Exe <path>."
    exit 1
}

$Exe = (Resolve-Path $Exe).Path
$WorkDir = Split-Path -Parent $Exe
$Config = Join-Path $WorkDir "config.ini"

if ($FirewallOnly) {
    Set-GatewayFirewallRule $Exe $Config
    exit 0
}

$Action = New-ScheduledTaskAction -Execute $Exe -Argument "--no-ui -c `"$Config`"" -WorkingDirectory $WorkDir
$Trigger = New-ScheduledTaskTrigger -AtStartup
$Settings = New-ScheduledTaskSettingsSet `
    -AllowStartIfOnBatteries `
    -DontStopIfGoingOnBatteries `
    -RestartCount 999 `
    -RestartInterval (New-TimeSpan -Minutes 1) `
    -ExecutionTimeLimit (New-TimeSpan -Days 0) `
    -StartWhenAvailable
$Principal = New-ScheduledTaskPrincipal -UserId "SYSTEM" -LogonType ServiceAccount -RunLevel Highest

Register-ScheduledTask -TaskName $TaskName -Action $Action -Trigger $Trigger -Settings $Settings -Principal $Principal -Force | Out-Null
Write-Host "Registered '$TaskName' (AtStartup, SYSTEM, --no-ui, restart on failure)."
if (-not $NoFirewall) { Set-GatewayFirewallRule $Exe $Config }
Write-Host "Start now:  Start-ScheduledTask -TaskName $TaskName"
Write-Host "Health:     http://127.0.0.1:8080/health  (if health_http_port=8080)"
