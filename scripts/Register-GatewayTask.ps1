#Requires -RunAsAdministrator
<#
.SYNOPSIS
  Register the TCP Serial Modbus Gateway as a Windows Scheduled Task that runs at startup
  (headless, auto-restart on failure). Prefer this over a fragile console .bat.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\Register-GatewayTask.ps1 -Exe C:\Gateway\tcp-serial-modbus-gateway.exe

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\Register-GatewayTask.ps1 -Unregister

.NOTES
  Without -Exe, uses tcp-serial-modbus-gateway.exe next to this script or one folder up.
  The task runs it with --no-ui and the config.ini in the .exe's folder.
#>
param(
    [string]$TaskName = "TcpSerialModbusGateway",
    [string]$Exe = "",
    [switch]$Unregister
)

if ($Unregister) {
    Unregister-ScheduledTask -TaskName $TaskName -Confirm:$false -ErrorAction SilentlyContinue
    Write-Host "Removed scheduled task '$TaskName'."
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
Write-Host "Start now:  Start-ScheduledTask -TaskName $TaskName"
Write-Host "Health:     http://127.0.0.1:8080/health  (if health_http_port=8080)"
