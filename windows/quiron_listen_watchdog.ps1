# 10-4 (Windows client) - watchdog for the dictation daemon.
# Runs as a Scheduled Task every 3 min (launched hidden by run-watchdog-hidden.vbs).
# Restarts the STT daemon if:
#   (a) it died (no process), or
#   (b) it runs stale code: quiron_listen.py was edited AFTER the process started.
# Never interrupts a dictation in progress for case (b) (honours the recording lock).
# On restart it can send a notification through an optional script ($notify).
# Compatible with Windows PowerShell 5.1 (the Scheduled Task runs it via powershell.exe).
# Keep this file ASCII-only: PowerShell 5.1 reads BOM-less files as ANSI.

$ErrorActionPreference = "Stop"

$script     = Join-Path $PSScriptRoot "quiron_listen.py"   # this repo folder, wherever it lives
$dir        = $PSScriptRoot
$pyw        = "C:\Python314\pythonw.exe"
$log        = Join-Path $env:USERPROFILE ".claude\quiron-watchdog.log"
$status     = Join-Path $env:USERPROFILE ".claude\quiron-watchdog-status.txt"
# Optional notifier (e.g. a Telegram relay). Skipped silently if the file does not exist.
$notify     = Join-Path $env:USERPROFILE ".claude\skills\tg-notify\notify.ps1"
$listenLock = Join-Path $env:TEMP "quiron-listening.lock"

function Log($m) {
    Add-Content -Path $log -Value ("[{0}] {1}" -f (Get-Date -Format "yyyy-MM-dd HH:mm:ss"), $m)
}

function Status($state) {
    Set-Content -Path $status -Value ("[{0}] {1}" -f (Get-Date -Format "yyyy-MM-dd HH:mm:ss"), $state)
}

function Get-Daemons {
    Get-CimInstance Win32_Process -Filter "Name='pythonw.exe' OR Name='python.exe'" |
        Where-Object { $_.CommandLine -like '*quiron_listen.py*' }
}

function Notify($reason, $newPid) {
    if (-not (Test-Path -LiteralPath $notify)) { return }
    $msg = "10-4 daemon restarted. Reason: $reason. Running again, PID=$newPid."
    # Isolated hidden process: an 'exit' inside notify.ps1 cannot kill this script.
    try {
        Start-Process -FilePath "powershell.exe" -WindowStyle Hidden -Wait -ArgumentList @(
            "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", $notify,
            "-Tag", "watchdog", "-Machine", $env:COMPUTERNAME, "-Done", $msg
        )
    } catch {
        Log "notify failed: $($_.Exception.Message)"
    }
}

function Restart-Daemon($reason) {
    foreach ($p in Get-Daemons) { Stop-Process -Id $p.ProcessId -Force }
    Start-Sleep -Milliseconds 500
    Start-Process -FilePath $pyw -ArgumentList "`"$script`"" -WorkingDirectory $dir
    Start-Sleep -Seconds 2
    $new = Get-Daemons | Select-Object -First 1
    $newPid = if ($new) { $new.ProcessId } else { "?" }
    Log "RESTART reason='$reason' newPid=$newPid"
    Status "restarted: $reason (PID=$newPid)"
    Notify $reason $newPid
}

# --- main ---
$daemons = @(Get-Daemons)

if ($daemons.Count -eq 0) {
    Restart-Daemon "daemon dead"
}
elseif ($daemons.Count -gt 1) {
    Restart-Daemon "multiple instances ($($daemons.Count))"
}
else {
    $proc      = $daemons[0]
    $fileMtime = (Get-Item $script).LastWriteTime
    $procStart = $proc.CreationDate
    if ($fileMtime -gt $procStart) {
        if (Test-Path $listenLock) {
            Log "stale code detected but dictation in progress (lock) -> postponed to next cycle"
            Status "stale-code, postponed (dictation in progress)"
        }
        else {
            Restart-Daemon ("stale code (file {0} > process {1})" -f $fileMtime.ToString('HH:mm:ss'), $procStart.ToString('HH:mm:ss'))
        }
    }
    else {
        Status "ok (PID=$($proc.ProcessId))"
    }
}
