# PowerShell script to create Desktop shortcut for Hubstaff Automator (Rust + Slint)
$ErrorActionPreference = "Stop"

$scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$targetExe = Join-Path $scriptDir "HubstaffAutomator.exe"
$desktopFolder = [System.Environment]::GetFolderPath([System.Environment+SpecialFolder]::Desktop)
$shortcutPath = Join-Path $desktopFolder "Hubstaff Automator.lnk"

$wshShell = New-Object -ComObject WScript.Shell
$shortcut = $wshShell.CreateShortcut($shortcutPath)
$shortcut.TargetPath = $targetExe
$shortcut.WorkingDirectory = $scriptDir
$shortcut.Description = "Hubstaff Auto Start, Lunch Pause & Time Out Widget (Rust + Slint)"
$shortcut.Save()

Write-Host "Desktop shortcut created at: $shortcutPath" -ForegroundColor Green
