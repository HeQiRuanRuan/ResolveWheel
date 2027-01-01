@echo off
setlocal DisableDelayedExpansion
echo Save your settings and close any old ResolveWheel settings tabs first.
echo Your saved settings will be preserved.
choice /C YN /M "Uninstall ResolveWheel for this user"
if errorlevel 2 exit /b
rem Use Windows PowerShell's own modules even when launched from PowerShell 7.
set "PSModulePath=%SystemRoot%\System32\WindowsPowerShell\v1.0\Modules"
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy RemoteSigned -File "%~dp0uninstall.ps1"
if errorlevel 1 (
    echo Uninstallation failed. Check the error above.
    pause
    exit /b 1
)
pause
