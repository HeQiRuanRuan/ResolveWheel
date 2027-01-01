# Run from PowerShell 7 after cargo build --release --locked.
# Include only shipping files. Never copy runtime state or test exports.
[CmdletBinding()]
param()
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$files = @(
    'target/release/ResolveWheel.exe',
    'bridge/resolve.py', 'bridge/templates.py', 'bridge/insert.py',
    'bridge/ResolveWheel.scriptlib',
    'bridge/Utility/ResolveWheel Start.py',
    'bridge/Utility/ResolveWheel Settings.py',
    'install.ps1', 'uninstall.ps1', 'installer/WheelInstaller.cs',
    'LICENSE', 'THIRD_PARTY_NOTICES.txt', 'README.md',
    'docs/guide.zh-CN.md', 'docs/guide.en.md', 'docs/images/settings.png',
    'docs/images/settings-entry.png', 'docs/images/effects-library.png',
    '安装轮盘.cmd', '卸载轮盘.cmd', '打开轮盘设置.cmd', '启动达芬奇与轮盘.cmd'
)
$dist = Join-Path $PSScriptRoot 'dist'
[void][IO.Directory]::CreateDirectory($dist)
$cargo = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'Cargo.toml') -Raw
if ($cargo -notmatch '(?m)^version\s*=\s*"(\d+\.\d+\.\d+)"') { throw 'Missing package version' }
$version = $Matches[1]
$path = Join-Path $dist "ResolveWheel-$version-Windows-x64.zip"
if (Test-Path -LiteralPath $path) { throw "Package already exists: $path" }
$tmp = Join-Path $dist ([guid]::NewGuid().ToString('N') + '.zip')
$zip = [IO.Compression.ZipFile]::Open($tmp, 'Create')
try {
    foreach ($entry in $files) {
        $source = Join-Path $PSScriptRoot $entry
        [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $source, $entry, 'Optimal')
    }
} finally {
    $zip.Dispose()
}
$extract = Join-Path $PSScriptRoot ('target/package-tests/' + [guid]::NewGuid().ToString('N'))
[IO.Compression.ZipFile]::ExtractToDirectory($tmp, $extract)
if (@(Get-ChildItem -LiteralPath $extract -Recurse -File).Count -ne $files.Count) {
    throw 'Unexpected file count'
}
foreach ($entry in $files) {
    $source = Get-FileHash -LiteralPath (Join-Path $PSScriptRoot $entry)
    $copy = Get-FileHash -LiteralPath (Join-Path $extract $entry)
    if ($source.Hash -ne $copy.Hash) { throw "Archive mismatch: $entry" }
}
$roaming = $env:APPDATA
$local = $env:LOCALAPPDATA
try {
    $env:APPDATA = Join-Path $extract 'fake user/Roaming'
    $env:LOCALAPPDATA = Join-Path $extract 'fake user/Local'
    & (Join-Path $extract 'install.ps1')
    & (Join-Path $extract 'install.ps1')
    $app = Join-Path $env:LOCALAPPDATA 'ResolveWheel'
    $manifest = Get-Content -LiteralPath (Join-Path $app 'install.manifest.json') -Raw | ConvertFrom-Json
    if ($manifest.version -cne $version) { throw 'Installer and Cargo versions do not match' }
    foreach ($file in @('ResolveWheel.exe', 'bridge/resolve.py', 'bridge/templates.py', 'bridge/insert.py')) {
        $source = if ($file -eq 'ResolveWheel.exe') { 'target/release/ResolveWheel.exe' } else { $file }
        $installed = Get-FileHash -LiteralPath (Join-Path $app $file)
        if ($installed.Hash -ne (Get-FileHash -LiteralPath (Join-Path $PSScriptRoot $source)).Hash) {
            throw "Package install mismatch: $file"
        }
    }
} finally {
    $env:APPDATA = $roaming
    $env:LOCALAPPDATA = $local
}
if (Test-Path -LiteralPath $path) {
    throw "Package already exists. Preserving both $path and $tmp."
}
[IO.File]::Move($tmp, $path)
Get-FileHash -LiteralPath $path
