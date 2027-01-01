@echo off
setlocal DisableDelayedExpansion
rem Use Windows PowerShell's own modules even when launched from PowerShell 7.
set "PSModulePath=%SystemRoot%\System32\WindowsPowerShell\v1.0\Modules"
echo Save your settings and close old ResolveWheel settings tabs before switching versions.
set "ps=%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe"
if "%~1"=="" (
    "%ps%" -NoProfile -ExecutionPolicy RemoteSigned -File "%~dp0install.ps1"
) else (
    echo Selected package: "%~f1"
    choice /C YN /M "Install this version and back up the saved settings"
    if errorlevel 2 exit /b
    "%ps%" -NoProfile -ExecutionPolicy RemoteSigned -File "%~dp0install.ps1" -PackagePath "%~f1"
)
if errorlevel 1 (
    echo Installation failed. Check the error above.
    pause
    exit /b 1
)
echo Ready. Open DaVinci Resolve to start ResolveWheel.
pause
