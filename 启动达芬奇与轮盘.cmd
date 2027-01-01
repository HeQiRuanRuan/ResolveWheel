@echo off
setlocal DisableDelayedExpansion
rem Optional one-shot launcher for Resolve editions that restrict startup libraries.
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -NonInteractive -Command ^
  "$ErrorActionPreference = 'Stop';" ^
  "$wheel = Join-Path $env:LOCALAPPDATA 'ResolveWheel\ResolveWheel.exe';" ^
  "$resolve = Join-Path $env:ProgramFiles 'Blackmagic Design\DaVinci Resolve\Resolve.exe';" ^
  "if (!(Test-Path -LiteralPath $wheel -PathType Leaf)) { throw 'ResolveWheel is not installed. Run install.ps1 first.' };" ^
  "$session = [Diagnostics.Process]::GetCurrentProcess().SessionId;" ^
  "function Find-SessionProcess($name) { [Diagnostics.Process]::GetProcessesByName($name) | Where-Object { $_.SessionId -eq $session } | Select-Object -First 1 };" ^
  "$editor = Find-SessionProcess 'Resolve';" ^
  "if (!$editor) { $editor = Start-Process -FilePath $resolve -WorkingDirectory (Split-Path -Parent $resolve) -PassThru };" ^
  "if (!$editor.HasExited -and !(Find-SessionProcess 'ResolveWheel')) { Start-Process -FilePath $wheel -WorkingDirectory (Split-Path -Parent $wheel) -WindowStyle Hidden };"
if errorlevel 1 (
  echo Unable to start Resolve and ResolveWheel.
  pause
  exit /b 1
)
exit /b 0
