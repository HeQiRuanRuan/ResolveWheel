# Keep this script beside install.ps1 so both use the same allowlist.
[CmdletBinding(SupportsShouldProcess = $true)]
param()

& (Join-Path $PSScriptRoot 'install.ps1') -Uninstall -WhatIf:$WhatIfPreference
