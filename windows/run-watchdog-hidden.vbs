' Runs the 10-4 watchdog HIDDEN (no window flash every 3 min, so it never
' steals focus from the terminal while the user is dictating).
' Looks for the watchdog in this .vbs's own folder.
' Window style 0 = hidden, False = don't wait.
Dim shell, fso, dir
Set shell = CreateObject("WScript.Shell")
Set fso = CreateObject("Scripting.FileSystemObject")
dir = fso.GetParentFolderName(WScript.ScriptFullName)
shell.Run "powershell.exe -NoProfile -ExecutionPolicy Bypass -File """ & dir & "\quiron_listen_watchdog.ps1""", 0, False
