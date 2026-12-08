# Quiron TTS - temp sweep
# Runs AtLogon via scheduled task. Clears stale mp3 + locks left by abrupt termination.
$ErrorActionPreference = 'SilentlyContinue'
Get-ChildItem -Path $env:TEMP -Filter 'quiron-*' -File | ForEach-Object {
    Remove-Item $_.FullName -Force
}
