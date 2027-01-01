@echo off
setlocal DisableDelayedExpansion
set "wheel=%LOCALAPPDATA%\ResolveWheel\ResolveWheel.exe"
if not exist "%wheel%" (
    echo ResolveWheel is not installed. Run install.ps1 first.
    pause
    exit /b 1
)
start "" "%wheel%" --settings
