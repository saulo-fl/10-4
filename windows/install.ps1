# Registers (or re-points) the 10-4 Scheduled Tasks to THIS folder.
# Usage:  powershell -ExecutionPolicy Bypass -File install.ps1
# Requires C:\Python314 with `pip install -r requirements.txt`.
$ErrorActionPreference = "Stop"
$dir = $PSScriptRoot
$pyw = "C:\Python314\pythonw.exe"

function Set-Task($name, $exe, $arguments, $trigger) {
    $action = New-ScheduledTaskAction -Execute $exe -Argument $arguments -WorkingDirectory $dir
    if (Get-ScheduledTask -TaskName $name -ErrorAction SilentlyContinue) {
        Set-ScheduledTask -TaskName $name -Action $action | Out-Null
        "updated: $name"
    } else {
        $settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit 0
        Register-ScheduledTask -TaskName $name -Action $action -Trigger $trigger -Settings $settings | Out-Null
        "created: $name"
    }
}

$atLogon    = New-ScheduledTaskTrigger -AtLogOn -User $env:USERNAME
$every3min  = New-ScheduledTaskTrigger -Once -At (Get-Date) -RepetitionInterval (New-TimeSpan -Minutes 3)

Set-Task "Quiron-Listen-Daemon"  $pyw          "`"$dir\quiron_listen.py`""        $atLogon
Set-Task "QuironListenWatchdog"  "wscript.exe" "`"$dir\run-watchdog-hidden.vbs`"" $every3min
