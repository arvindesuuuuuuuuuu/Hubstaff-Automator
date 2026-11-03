@echo off
setlocal
cd /d "%~dp0"

where pythonw >nul 2>&1
if %errorlevel% equ 0 (
    start "" pythonw "%~dp0launch_hubstaff_widget.py" %*
    exit /b 0
)

where py >nul 2>&1
if %errorlevel% equ 0 (
    start "" py -3 "%~dp0launch_hubstaff_widget.py" %*
    exit /b 0
)

where python >nul 2>&1
if %errorlevel% equ 0 (
    start "" python "%~dp0launch_hubstaff_widget.py" %*
    exit /b 0
)

echo [ERROR] Python was not found in PATH. Please install Python or add it to PATH.
pause
