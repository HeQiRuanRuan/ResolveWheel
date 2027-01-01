# All targets, scripts and binaries in this test are disposable text fixtures.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$version = (Select-String -LiteralPath (Join-Path $root 'Cargo.toml') -Pattern '^version\s*=\s*"([0-9.]+)"').Matches[0].Groups[1].Value
$testDir = Join-Path $root ('target\install-tests\' + [guid]::NewGuid().ToString('N'))
$appData = $env:APPDATA
$localAppData = $env:LOCALAPPDATA

function Assert-WheelTest([bool] $Condition, [string] $Message) {
    if (!$Condition) { throw $Message }
}

try {
    $env:APPDATA = Join-Path $testDir 'Fake Roaming'
    $env:LOCALAPPDATA = Join-Path $testDir ('Fake Local ' + [char]0x526a + [char]0x8f91)
    $app = Join-Path $env:LOCALAPPDATA 'ResolveWheel'
    $scripts = Join-Path $env:APPDATA 'Blackmagic Design\DaVinci Resolve\Support\Fusion\Scripts'
    $exe = Join-Path $app 'ResolveWheel.exe'
    $config = Join-Path $app 'settings.json'
    $keys = Join-Path $app 'keyboard.txt'
    $backups = Join-Path $app 'backups'
    $receipt = Join-Path $app 'install.manifest.json'
    $templates = Join-Path $app 'bridge\templates.py'
    $insert = Join-Path $app 'bridge\insert.py'
    $lib = Join-Path $scripts 'ResolveWheel.scriptlib'
    $setup = Join-Path $testDir 'install.ps1'
    $remove = Join-Path $testDir 'uninstall.ps1'
    [void][IO.Directory]::CreateDirectory($testDir)
    Copy-Item -LiteralPath (Join-Path $root 'install.ps1') -Destination $setup
    Copy-Item -LiteralPath (Join-Path $root 'uninstall.ps1') -Destination $remove
    [void][IO.Directory]::CreateDirectory((Join-Path $testDir 'installer'))
    Copy-Item -LiteralPath (Join-Path $root 'installer\WheelInstaller.cs') -Destination (Join-Path $testDir 'installer')
    foreach ($name in @('target\release\ResolveWheel.exe','bridge\resolve.py',
                         'bridge\templates.py','bridge\insert.py',
                         'bridge\Utility\ResolveWheel Start.py','bridge\Utility\ResolveWheel Settings.py',
                         'bridge\ResolveWheel.scriptlib')) {
        $path = Join-Path $testDir $name
        [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($path))
        [IO.File]::WriteAllText($path, 'v1')
    }

    & $setup -WhatIf
    Assert-WheelTest (!(Test-Path -LiteralPath $exe)) 'WhatIf made changes'
    [void][IO.Directory]::CreateDirectory($scripts)
    [IO.File]::WriteAllText($lib, 'user')
    $rejected = $false
    try { & $setup } catch { $rejected = $true }
    Assert-WheelTest ($rejected -and !(Test-Path -LiteralPath $exe)) 'Expected conflict before install'
    Assert-WheelTest ([IO.File]::ReadAllText($lib) -eq 'user') 'Unmanaged file overwritten'
    Remove-Item -LiteralPath $lib
    & $setup
    & $setup
    Assert-WheelTest ([IO.File]::ReadAllText($exe) -eq 'v1') 'Install failed'
    Assert-WheelTest ([IO.File]::ReadAllText($templates) -eq 'v1') 'Missing template catalog'
    Assert-WheelTest ([IO.File]::ReadAllText($insert) -eq 'v1') 'Missing template dispatcher'
    $first = [IO.File]::ReadAllText($receipt) | ConvertFrom-Json
    Assert-WheelTest ($first.version -eq $version) 'Missing version in receipt'

    # A newer receipt must not block a downgrade. An older script can also
    # rewrite it without any version field. Neither needs to touch the payload.
    $first.version = '0.4.10'
    [IO.File]::WriteAllText($receipt, ($first | ConvertTo-Json -Depth 4))
    & $setup
    Assert-WheelTest (([IO.File]::ReadAllText($receipt) | ConvertFrom-Json).version -eq $version) 'Downgrade rejected'
    $first.PSObject.Properties.Remove('version')
    [IO.File]::WriteAllText($receipt, ($first | ConvertTo-Json -Depth 4))
    & $setup
    Assert-WheelTest (([IO.File]::ReadAllText($receipt) | ConvertFrom-Json).version -eq $version) 'Legacy receipt not migrated'
    [IO.File]::WriteAllText((Join-Path $testDir 'target\release\ResolveWheel.exe'), 'v2')
    [IO.File]::WriteAllText($config, 'custom settings')
    [IO.File]::WriteAllText($keys, 'custom keys')
    $invalidZip = Join-Path $testDir 'ResolveWheel-0.2.1-Windows-x64.zip'
    [IO.File]::WriteAllText($invalidZip, 'not a package')
    $rejected = $false
    try { & $setup -PackagePath $invalidZip } catch { $rejected = $true }
    Assert-WheelTest ($rejected -and !(Test-Path -LiteralPath $backups)) 'Unverified package accepted or backed up'

    # Simulate damaged and pre-0.4.0 receipts independently. An old receipt
    # gives no authority to overwrite either module, even if hashes match.
    $record = [IO.File]::ReadAllText($receipt) | ConvertFrom-Json
    $record.hashes.PSObject.Properties.Remove('templates')
    [IO.File]::WriteAllText($receipt, ($record | ConvertTo-Json -Depth 4))
    $rejected = $false
    try { & $setup } catch { $rejected = $_.Exception.Message -like 'Incomplete manifest:*' }
    Assert-WheelTest $rejected 'A partial pair of module hashes was accepted'
    $record.hashes.PSObject.Properties.Remove('insert')
    $legacy = $record | ConvertTo-Json -Depth 4
    [IO.File]::WriteAllText($receipt, $legacy)
    foreach ($path in @($templates, $insert)) {
        $rejected = $false
        try { & $setup } catch { $rejected = $_.Exception.Message -like 'Preserved unmanaged or modified file:*' }
        Assert-WheelTest $rejected "Legacy upgrade adopted $path"
        Assert-WheelTest ([IO.File]::ReadAllText($exe) -eq 'v1') 'Conflict partially upgraded binary'
        Assert-WheelTest ([IO.File]::ReadAllText($path) -eq 'v1') 'Conflict changed a user file'
        Remove-Item -LiteralPath $path
    }
    & $setup -WhatIf
    Assert-WheelTest (!(Test-Path -LiteralPath $insert)) 'Upgrade WhatIf made changes'
    Assert-WheelTest (!(Test-Path -LiteralPath $backups)) 'Refusals or WhatIf created a backup'
    [IO.File]::WriteAllText($backups, 'conflict')
    $rejected = $false
    try { & $setup } catch { $rejected = $true }
    Assert-WheelTest ($rejected -and [IO.File]::ReadAllText($exe) -eq 'v1') 'Failed backup did not stop install'
    Assert-WheelTest ([IO.File]::ReadAllText($backups) -eq 'conflict') 'Changed colliding backup file'
    Remove-Item -LiteralPath $backups
    & $setup
    Assert-WheelTest ([IO.File]::ReadAllText($exe) -eq 'v2') 'Upgrade failed'
    Assert-WheelTest ([IO.File]::ReadAllText($config) -eq 'custom settings') 'Upgrade changed settings'
    $upgraded = [IO.File]::ReadAllText($receipt) | ConvertFrom-Json
    Assert-WheelTest ($upgraded.hashes.templates -eq (Get-FileHash -LiteralPath $templates).Hash) 'Catalog hash missing'
    Assert-WheelTest ($upgraded.hashes.insert -eq (Get-FileHash -LiteralPath $insert).Hash) 'Dispatcher hash missing'
    & $setup
    $copies = @(Get-ChildItem -LiteralPath $backups -Directory)
    Assert-WheelTest ($copies.Count -eq 1) 'Expected one backup, including no-op reinstall'
    Assert-WheelTest ([IO.File]::ReadAllText((Join-Path $copies[0].FullName 'settings.json')) -eq 'custom settings') 'Wrong settings backup'
    Assert-WheelTest ([IO.File]::ReadAllText((Join-Path $copies[0].FullName 'keyboard.txt')) -eq 'custom keys') 'Wrong keyboard backup'

    # Fail on the final receipt replacement after changing the wheel. The
    # original receipt, executable and user files must survive together.
    $source = Join-Path $testDir 'target\release\ResolveWheel.exe'
    [IO.File]::WriteAllText($source, 'v3')
    $unchanged = [IO.File]::ReadAllText($receipt)
    $locked = [IO.File]::OpenRead($receipt)
    $rejected = $false
    try { & $setup } catch { $rejected = $true } finally { $locked.Dispose() }
    Assert-WheelTest ($rejected -and [IO.File]::ReadAllText($exe) -eq 'v2') 'Failed upgrade did not rollback'
    Assert-WheelTest ([IO.File]::ReadAllText($receipt) -ceq $unchanged) 'Failed upgrade changed the receipt'
    Assert-WheelTest ([IO.File]::ReadAllText($config) -ceq 'custom settings') 'Rollback changed configuration'
    Assert-WheelTest (@(Get-ChildItem -LiteralPath $app -Filter '.rw-*' -Recurse -Force).Count -eq 0) 'Temporary files remained'
    & $setup
    Assert-WheelTest ([IO.File]::ReadAllText($exe) -eq 'v3') 'Retry failed'
    Remove-Item -LiteralPath $insert
    & $setup
    Assert-WheelTest ([IO.File]::ReadAllText($insert) -eq 'v1') 'Repair failed'
    [IO.File]::WriteAllText($insert, 'changed')
    $rejected = $false
    try { & $setup } catch { $rejected = $true }
    Assert-WheelTest $rejected 'Expected refusal to overwrite a modified dispatcher'
    [IO.File]::WriteAllText($insert, 'v1')
    [IO.File]::WriteAllText($lib, 'changed')
    $rejected = $false
    try { & $setup } catch { $rejected = $true }
    Assert-WheelTest $rejected 'Expected refusal to overwrite a modified script'
    & $remove -WhatIf
    Assert-WheelTest (Test-Path -LiteralPath $exe) 'WhatIf uninstalled files'
    & $remove
    Assert-WheelTest (!(Test-Path -LiteralPath $exe)) 'Uninstall did not remove the binary'
    Assert-WheelTest (!(Test-Path -LiteralPath $templates)) 'Uninstall did not remove the catalog'
    Assert-WheelTest (!(Test-Path -LiteralPath $insert)) 'Uninstall did not remove the dispatcher'
    Assert-WheelTest ([IO.File]::ReadAllText($lib) -eq 'changed') 'Uninstall removed a modified script'
    Assert-WheelTest ([IO.File]::ReadAllText($config) -eq 'custom settings') 'Uninstall removed settings'
    [IO.File]::WriteAllText($lib, 'v1')
    & $remove
    Assert-WheelTest (!(Test-Path -LiteralPath $lib)) 'Cleanup of restored product file failed'
    Assert-WheelTest ([IO.File]::ReadAllText((Join-Path $copies[0].FullName 'settings.json')) -eq 'custom settings') 'Uninstall removed backup'
    [IO.File]::WriteAllText($receipt, $legacy)
    [IO.File]::WriteAllText($templates, 'user')
    [IO.File]::WriteAllText($insert, 'v1')
    [IO.File]::WriteAllText($exe, 'v1')
    & $remove
    Assert-WheelTest (!(Test-Path -LiteralPath $exe)) 'Legacy uninstall left a managed binary'
    Assert-WheelTest ([IO.File]::ReadAllText($templates) -eq 'user') 'Legacy uninstall removed user catalog'
    Assert-WheelTest ([IO.File]::ReadAllText($insert) -eq 'v1') 'Legacy uninstall adopted unmanaged dispatcher'
    Assert-WheelTest ([IO.File]::ReadAllText($config) -eq 'custom settings') 'Legacy uninstall changed settings'
    Write-Output "Installer tests passed on PowerShell $($PSVersionTable.PSVersion)."
} finally {
    $env:APPDATA = $appData
    $env:LOCALAPPDATA = $localAppData
    # Leave the isolated fixtures under the ignored target tree for inspection.
}
