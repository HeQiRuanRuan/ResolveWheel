# Per-user installer for Windows PowerShell 5.1 and PowerShell 7.
[CmdletBinding(SupportsShouldProcess = $true, DefaultParameterSetName = 'Install')]
param(
    [Parameter(ParameterSetName = 'Remove')] [switch] $Uninstall,
    [Parameter(ParameterSetName = 'Install')] [ValidateNotNullOrEmpty()] [string] $PackagePath
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$action = if ($Uninstall) { 'Uninstall ResolveWheel' } elseif ($PackagePath) {
    $PackagePath = (Get-Item -LiteralPath $PackagePath -ErrorAction Stop).FullName
    "Install ResolveWheel from $PackagePath"
} else { 'Install or replace ResolveWheel' }
if (!$PSCmdlet.ShouldProcess("$env:LOCALAPPDATA and $env:APPDATA", $action)) { return }

# A PowerShell session can run several different releases in either order.
# Load each distinct engine once, without reusing another package's class.
$source = Join-Path $PSScriptRoot 'installer\WheelInstaller.cs'
$code = [IO.File]::ReadAllText($source, [Text.Encoding]::UTF8)
$sha = [Security.Cryptography.SHA256]::Create()
try { $key = [BitConverter]::ToString($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($code))).Replace('-', '') }
finally { $sha.Dispose() }
$namespace = "ResolveWheel_$key"
$typeName = "$namespace.WheelInstaller"
if (-not ($typeName -as [type])) {
    $definition = "namespace $namespace {`n$code`n}"
    if ($PSVersionTable.PSEdition -eq 'Desktop') {
        Add-Type -TypeDefinition $definition -ReferencedAssemblies 'System','System.Core','System.Xml','System.Runtime.Serialization','System.IO.Compression'
    } else {
        Add-Type -TypeDefinition $definition
    }
}
$engine = $typeName -as [type]
$messages = [Collections.Generic.List[string]]::new()
try {
    $engine::Execute($PSScriptRoot, $PackagePath, $Uninstall.IsPresent, [Action[string]] { param($line) $messages.Add($line) })
} catch {
    throw $_.Exception.GetBaseException().Message
} finally {
    $messages.ToArray()
}
