<#
.SYNOPSIS
Build, unpack and verify a native Windows x64 MSI with WPF and Rust.
.DESCRIPTION
-TeamUrl is a fixed HTTPS workspace origin. -Version is the three-part MSI
release number. -PrepareOnly performs all checks under output/, without
touching release/. No installation is performed. By default builds are offline.
Signing is opt-in and requires both -SigningThumbprint and -TimestampUrl.
#>
[CmdletBinding()]
param(
    [ValidateNotNullOrEmpty()][string]$TeamUrl='https://203.0.113.10:8443',
    [ValidatePattern('\A(0|[1-9][0-9]{0,2})\.(0|[1-9][0-9]{0,2})\.(0|[1-9][0-9]{0,4})\z')][string]$Version='2.1.1',
    [switch]$PrepareOnly,
    [string]$SigningThumbprint,
    [string]$TimestampUrl
)
$ErrorActionPreference = 'Stop'
if ([bool]$SigningThumbprint -ne [bool]$TimestampUrl) { throw 'Supply both -SigningThumbprint and -TimestampUrl for signing.' }
$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$number = [version]$Version
if ($number.Major -gt 255 -or $number.Minor -gt 255 -or $number.Build -gt 65534 -or $number -eq [version]'0.0.0') {
    throw 'MSI version must be between 0.0.1 and 255.255.65534.'
}
if (![Environment]::Is64BitOperatingSystem -or $env:OS -ne 'Windows_NT') { throw 'Use x64 Windows.' }
$name = "GPT-API-$Version-x64.msi"
$release = Join-Path $root 'release'
$destination = Join-Path $release $name
$stage = Join-Path $root ('output/native-msi-' + [guid]::NewGuid().ToString('N'))
$package = Join-Path $stage $name
# One product family per Windows user. Keep these stable across releases.
$upgrade = '{84E77E31-E533-41A8-86F2-D57D6D0CA4F7}'
$component = '{C677FC1E-4444-418B-8B4D-1A138A2A9F86}'
$engineComponent = '{FB38D06B-07B5-42E4-BF94-710B1D18F106}'
$product = [guid]::NewGuid().ToString('B').ToUpperInvariant()
$packageCode = [guid]::NewGuid().ToString('B').ToUpperInvariant()

function Assert-ReleaseVersion {
    if (Test-Path -LiteralPath "$destination.sha256") { throw 'Checksum already exists. Use a new version.' }
    if (Test-Path -LiteralPath $release) {
        foreach ($item in Get-ChildItem -LiteralPath $release -File -Filter 'GPT-API-*-x64.msi') {
            if ($item.Name -match '^GPT-API-(\d+\.\d+\.\d+)-x64\.msi$' -and [version]$Matches[1] -ge $number) {
                throw "Use a release version higher than $($Matches[1])."
            }
        }
    }
}
function Get-Digest([string]$Path) {
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}
# Use IDispatch explicitly; Windows PowerShell and PowerShell Core expose
# different dynamic adapters for the Windows Installer Automation interfaces.
function Invoke-MsiMethod($Object,[string]$Method,[object[]]$Parameters=@()) {
    for ($i=0; $i -lt $Parameters.Length; ++$i) { $Parameters[$i] = $Parameters[$i].PSObject.BaseObject }
    $result = $Object.GetType().InvokeMember($Method,'InvokeMethod',$null,$Object,$Parameters)
    if ($null -ne $result) { return $result }
}
function Read-MsiColumn($Database,[string]$Sql) {
    $view = Invoke-MsiMethod $Database OpenView @($Sql)
    try {
        Invoke-MsiMethod $view Execute
        while ($record = Invoke-MsiMethod $view Fetch) {
            $record.GetType().InvokeMember('StringData','GetProperty',$null,$record,@(1))
        }
    } finally { Invoke-MsiMethod $view Close }
}
function Add-MsiStream($Database,[string]$Sql,[string]$Key,[string]$Source) {
    $view = Invoke-MsiMethod $Database OpenView @($Sql)
    $record = $null
    try {
        $record = Invoke-MsiMethod $installer CreateRecord @(2)
        $record.GetType().InvokeMember('StringData','SetProperty',$null,$record,@(1,$Key))
        Invoke-MsiMethod $record SetStream @(2,$Source)
        Invoke-MsiMethod $view Execute @($record)
    } finally {
        Invoke-MsiMethod $view Close
        if ($record) { [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($record) }
        [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($view)
    }
}
function Export-MsiStream($Database,[string]$Sql,[string]$Path,[string]$Original) {
    $view = Invoke-MsiMethod $Database OpenView @($Sql)
    try {
        Invoke-MsiMethod $view Execute
        $record = Invoke-MsiMethod $view Fetch
        $size = $record.GetType().InvokeMember('DataSize','GetProperty',$null,$record,@(1))
        if ($size -ne (Get-Item -LiteralPath $Original).Length) { throw "Unexpected stream length: $Path" }
        # msiReadStreamBytes returns one Unicode character per byte.
        $bytes = Invoke-MsiMethod $record ReadStream @(1,$size,1)
        [IO.File]::WriteAllBytes($Path,[Text.Encoding]::GetEncoding(28591).GetBytes($bytes))
        if ((Get-Digest $Path) -ne (Get-Digest $Original)) { throw "Stream mismatch: $Path" }
    } finally { Invoke-MsiMethod $view Close }
}

# Templates for the standard MSI import format. ~ is a tab. The third
# line of each generated .idt holds the table name and primary key(s).
$tables = @{}
function Add-MsiTable([string]$Table,[string]$Keys,[string]$Rows) {
    $lines = @($Rows.Trim() -split '\r?\n')
    $columns = $lines[0].Split('~').Length
    foreach ($line in $lines) {
        if ($line.Split('~').Length -ne $columns) { throw "Bad $Table layout: $line" }
    }
    $path = Join-Path $stage ($Table+'.idt')
    $content = @($lines[0],$lines[1],"$Table~$Keys") + @($lines | Select-Object -Skip 2)
    [IO.File]::WriteAllLines($path,($content -replace '~',[char]9),[Text.Encoding]::ASCII)
    $tables[$Table] = $path
}
function Add-MsiSequence([string]$Table,[string]$Steps) {
    Add-MsiTable $Table Action ("Action~Condition~Sequence"+[Environment]::NewLine+'s72~S255~I2'+[Environment]::NewLine+$Steps)
}
function New-ClientTables {
    Add-MsiTable _SummaryInformation PropertyId @"
PropertyId~Value
i2~l255
1~1252
2~Installation Database
3~GPT-API
4~GPT-API
5~Installer
6~GPT-API Windows x64 team client
7~x64;1033
9~$packageCode
14~500
15~10
18~GPT-API MSI builder
19~2
"@
    Add-MsiTable Property Property @"
Property~Value
s72~l0
ProductName~GPT-API
ProductCode~$product
UpgradeCode~$upgrade
ProductVersion~$Version
ProductLanguage~1033
Manufacturer~GPT-API
ARPPRODUCTICON~AppIcon.ico
ARPNOMODIFY~1
SecureCustomProperties~OLDERCLIENT;CURRENTORNEWER;NET48RELEASE
"@
    # Upgrade: min-inclusive + only-detect for equal/newer versions.
    # Previous products are removed inside the transaction, before file copying.
    Add-MsiTable Upgrade 'UpgradeCode~VersionMin~VersionMax~Language~Attributes' @"
UpgradeCode~VersionMin~VersionMax~Language~Attributes~Remove~ActionProperty
s38~S20~S20~S255~i4~S255~s72
$upgrade~~$Version~~0~~OLDERCLIENT
$upgrade~$Version~~~258~~CURRENTORNEWER
"@
    # Windows Installer opens this table on every AppSearch. No Net48 row:
    # RegLocator must read the raw registry value, not look for a file.
    Add-MsiTable Signature Signature @'
Signature~FileName~MinVersion~MaxVersion~MinSize~MaxSize~MinDate~MaxDate~Languages
s72~s255~S20~S20~I4~I4~I4~I4~S255
'@
    # REG_DWORD is returned with the MSI raw '#' prefix. 18 = raw 64-bit.
    Add-MsiTable RegLocator Signature_ @'
Signature_~Root~Key~Name~Type
s72~i2~s255~S255~I2
Net48~2~SOFTWARE\Microsoft\NET Framework Setup\NDP\v4\Full~Release~18
'@
    Add-MsiTable AppSearch 'Property~Signature_' @'
Property~Signature_
s72~s72
NET48RELEASE~Net48
'@
    Add-MsiTable LaunchCondition Condition @'
Condition~Description
s255~l255
Installed OR NOT CURRENTORNEWER~This version or a newer GPT-API client is already installed.
Installed OR (VersionNT64 AND NOT ALLUSERS)~Install GPT-API for the current user on 64-bit Windows.
Installed OR (NET48RELEASE AND NET48RELEASE >= "#528040")~GPT-API requires .NET Framework 4.8 or later.
'@
    Add-MsiTable Directory Directory @'
Directory~Directory_Parent~DefaultDir
s72~S72~l255
TARGETDIR~~SourceDir
LocalAppDataFolder~TARGETDIR~.
UserPrograms~LocalAppDataFolder~Programs
ClientDir~UserPrograms~GPT-API
ProgramMenuFolder~TARGETDIR~.
DesktopFolder~TARGETDIR~.
'@
    Add-MsiTable Feature Feature @'
Feature~Feature_Parent~Title~Description~Display~Level~Directory_~Attributes
s38~S38~L64~L255~I2~i2~S72~i2
Client~~GPT-API~~1~1~~24
'@
    Add-MsiTable FeatureComponents 'Feature_~Component_' @'
Feature_~Component_
s38~s72
Client~ClientComponent
Client~EngineComponent
'@
    # 260 = 64-bit + registry key path. Both unadvertised shortcuts
    # and their target belong to this same per-user component.
    Add-MsiTable Component Component @"
Component~ComponentId~Directory_~Attributes~Condition~KeyPath
s72~S38~s72~i2~S255~S72
ClientComponent~$component~ClientDir~260~~ClientPath
EngineComponent~$engineComponent~ClientDir~260~~EnginePath
"@
    Add-MsiTable Registry Registry @'
Registry~Root~Key~Name~Value~Component_
s72~i2~l255~L255~L0~s72
ClientPath~1~Software\GPT-API\TeamClient~InstallPath~[ClientDir]~ClientComponent
EnginePath~1~Software\GPT-API\TeamClient~EnginePath~[#EngineExe]~EngineComponent
'@
    Add-MsiTable File File @"
File~Component_~FileName~FileSize~Version~Language~Attributes~Sequence
s72~s72~l255~i4~S72~S20~I2~i4
ClientExe~ClientComponent~GPT-API.exe~$exeSize~$exeVersion~0~512~1
EngineExe~EngineComponent~GPTENGIN.EXE|GPT-API.Engine.exe~$engineSize~$exeVersion~0~512~2
"@
    Add-MsiTable Media DiskId @'
DiskId~LastSequence~DiskPrompt~Cabinet~VolumeLabel~Source
i2~i4~L64~S255~S32~S72
1~2~~#payload.cab~~
'@
    Add-MsiTable Icon Name @'
Name~Data
s72~v0
'@
    Add-MsiTable Shortcut Shortcut @'
Shortcut~Directory_~Name~Component_~Target~Arguments~Description~Hotkey~Icon_~IconIndex~ShowCmd~WkDir~DisplayResourceDLL~DisplayResourceId~DescriptionResourceDLL~DescriptionResourceId
s72~s72~l128~s72~s72~S255~L255~I2~S72~I2~I2~S72~S255~I2~S255~I2
MenuLink~ProgramMenuFolder~GPT-API~ClientComponent~[#ClientExe]~~GPT-API~~~~1~ClientDir~~~~
DesktopLink~DesktopFolder~GPT-API~ClientComponent~[#ClientExe]~~GPT-API~~~~1~ClientDir~~~~
'@
    # A null FileName removes only the empty application folder.
    Add-MsiTable RemoveFile FileKey @'
FileKey~Component_~FileName~DirProperty~InstallMode
s72~s72~L255~s72~i2
ClientFolder~ClientComponent~~ClientDir~2
'@
    Add-MsiSequence InstallExecuteSequence @'
FindRelatedProducts~~25
AppSearch~~50
LaunchConditions~~100
ValidateProductID~~700
CostInitialize~~800
FileCost~~900
CostFinalize~~1000
InstallValidate~~1400
InstallInitialize~~1500
RemoveExistingProducts~OLDERCLIENT~1501
ProcessComponents~~1600
UnpublishFeatures~~1800
RemoveRegistryValues~~2600
RemoveShortcuts~~3200
RemoveFiles~~3500
InstallFiles~~4000
CreateShortcuts~~4500
WriteRegistryValues~~5000
RegisterUser~~6000
RegisterProduct~~6100
PublishFeatures~~6300
PublishProduct~~6400
InstallFinalize~~6600
'@
    Add-MsiSequence InstallUISequence @'
FindRelatedProducts~~25
AppSearch~~50
LaunchConditions~~100
ValidateProductID~~700
CostInitialize~~800
FileCost~~900
CostFinalize~~1000
ExecuteAction~~1300
'@
    Add-MsiSequence AdminExecuteSequence @'
CostInitialize~~800
FileCost~~900
CostFinalize~~1000
InstallValidate~~1400
InstallInitialize~~1500
InstallAdminPackage~~3900
InstallFiles~~4000
InstallFinalize~~6600
'@
    Add-MsiSequence AdminUISequence @'
CostInitialize~~800
FileCost~~900
CostFinalize~~1000
ExecuteAction~~1300
'@
    Add-MsiSequence AdvtExecuteSequence @'
CostInitialize~~800
CostFinalize~~1000
InstallValidate~~1400
InstallInitialize~~1500
PublishFeatures~~6300
PublishProduct~~6400
InstallFinalize~~6600
'@
}
function New-ClientPackage {
    $db = Invoke-MsiMethod $installer OpenDatabase @($package,3)
    try {
        foreach ($table in $tables.Keys) {
            try { Invoke-MsiMethod $db Import @($stage,($table+'.idt')) }
            catch { throw "Import of $table failed: $_" }
        }
        Add-MsiStream $db 'INSERT INTO `_Streams` (`Name`, `Data`) VALUES (?, ?)' 'payload.cab' $cab
        Add-MsiStream $db 'INSERT INTO `Icon` (`Name`, `Data`) VALUES (?, ?)' 'AppIcon.ico' $icon
        Invoke-MsiMethod $db Commit
    } finally { [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($db) }
}


function Read-TableRows([string]$Table) {
    Get-Content -LiteralPath (Join-Path $audit "$Table.idt") |
        ConvertFrom-Csv -Delimiter ([char]9) | Select-Object -Skip 2
}
function Test-ClientLifecycle {
    $rules = @(Read-TableRows Upgrade)
    foreach ($existing in @([version]'0.0.0',[version]'1.0.0',[version]'1.1.0',[version]'2.0.0',[version]'2.0.1',[version]'2.0.2',[version]'2.1.0',$number,[version]'255.255.65535')) {
        $selected = @($rules | Where-Object {
            $flags = [int]$_.Attributes
            (!$_.VersionMin -or $existing -gt [version]$_.VersionMin -or
                (($flags -band 256) -and $existing -eq [version]$_.VersionMin)) -and
            (!$_.VersionMax -or $existing -lt [version]$_.VersionMax -or
                (($flags -band 512) -and $existing -eq [version]$_.VersionMax))
        })
        $older = $existing -lt $number
        if ($selected.Count -ne 1 -or $selected[0].UpgradeCode -ne $upgrade -or
            ($older -and ($selected[0].ActionProperty -ne 'OLDERCLIENT' -or ([int]$selected[0].Attributes -band 2))) -or
            (!$older -and ($selected[0].ActionProperty -ne 'CURRENTORNEWER' -or !([int]$selected[0].Attributes -band 2)))) {
            throw "Upgrade rule failed for $existing"
        }
    }
    $steps = @{}
    foreach ($row in Read-TableRows InstallExecuteSequence) { $steps[$row.Action] = [int]$row.Sequence }
    if (!$steps.AppSearch -or $steps.AppSearch -ge $steps.LaunchConditions -or
        $steps.FindRelatedProducts -ge $steps.LaunchConditions -or
        $steps.RemoveExistingProducts -ne ($steps.InstallInitialize+1) -or
        $steps.RemoveExistingProducts -ge $steps.ProcessComponents -or
        (Read-TableRows LaunchCondition).Condition -notcontains 'Installed OR NOT CURRENTORNEWER') {
        throw 'Upgrade ordering or version guard missing.'
    }
    # Model only the resources this package actually owns. No registry, user
    # profile, shortcut or Windows Installer session is ever created here.
    $files = @(Read-TableRows File | Sort-Object Sequence)
    $keys = @(Read-TableRows Registry)
    $links = @(Read-TableRows Shortcut)
    $folder = @(Read-TableRows RemoveFile)
    $parts = @(Read-TableRows Component)
    $map = @(Read-TableRows FeatureComponents)
    if ($files.Count -ne 2 -or $keys.Count -ne 2 -or $parts.Count -ne 2 -or $map.Count -ne 2 -or
        $files[0].FileName -cne 'GPT-API.exe' -or $files[1].FileName -cne 'GPTENGIN.EXE|GPT-API.Engine.exe' -or
        $folder.Count -ne 1 -or $folder[0].DirProperty -ne 'ClientDir' -or $folder[0].FileName -or
        $folder[0].InstallMode -ne '2' -or $links.Count -ne 2 -or (Read-TableRows Media).LastSequence -ne '2') {
        throw 'Unexpected package contents.'
    }
    $owned = @{}
    $filenames = @()
    foreach ($file in $files) {
        $part = @($parts | Where-Object { $_.Component -eq $file.Component_ })
        $reg = @($keys | Where-Object { $_.Component_ -eq $file.Component_ })
        if ($part.Count -ne 1 -or $reg.Count -ne 1 -or $part[0].KeyPath -ne $reg[0].Registry -or
            $part[0].Attributes -ne '260' -or $part[0].Directory_ -ne 'ClientDir' -or
            $reg[0].Root -ne '1' -or $reg[0].Key -ne 'Software\GPT-API\TeamClient' -or
            $map.Component_ -notcontains $file.Component_ -or $file.Version -ne "$Version.0") {
            throw "Unexpected component ownership: $($file.File)"
        }
        $filename = $file.FileName.Split('|')[-1]
        $filenames += $filename
        $owned[$filename] = 'new-client'
        $owned['HKCU\'+$reg[0].Key+'\'+$reg[0].Name] = $reg[0].Value
    }
    foreach ($link in $links) {
        if ($link.Component_ -ne 'ClientComponent' -or $link.Target -ne '[#ClientExe]') { throw 'Broken link.' }
        $owned[$link.Directory_+'\'+$link.Name+'.lnk'] = $link.Target
    }
    if ($owned.Count -ne 6) { throw 'Expected two component keys, two files and two links.' }
    $profile = @{'Baili\TeamWebView2\history'='preserved';'GPT-API\history'='preserved';'unowned.txt'='preserved'}
    foreach ($key in $owned.Keys) {
        if ($key -notlike '*Engine*') { $profile[$key] = 'old' }
    }
    foreach ($action in Read-TableRows InstallExecuteSequence | Sort-Object {[int]$_.Sequence}) {
        switch ($action.Action) {
            'RemoveExistingProducts' { foreach ($key in $owned.Keys) { $profile.Remove($key) } }
            'InstallFiles' { foreach ($key in $filenames) { $profile[$key] = $owned[$key] } }
            'CreateShortcuts' { foreach ($key in $owned.Keys) { if ($key.EndsWith('.lnk')) { $profile[$key]=$owned[$key] } } }
            'WriteRegistryValues' { foreach ($key in $owned.Keys) { if ($key.StartsWith('HKCU\')) { $profile[$key]=$owned[$key] } } }
        }
    }
    foreach ($key in $owned.Keys) { if ($profile[$key] -ne $owned[$key]) { throw 'Upgrade simulation failed.' } }
    foreach ($file in $filenames) {
        $profile.Remove($file)
        if ($steps.InstallFiles) { $profile[$file] = $owned[$file] }
        if ($profile[$file] -ne 'new-client') { throw 'Repair simulation failed.' }
    }
    if (!$steps.RemoveShortcuts -or !$steps.RemoveFiles -or !$steps.RemoveRegistryValues) { throw 'Incomplete uninstall.' }
    foreach ($key in $owned.Keys) { $profile.Remove($key) }
    if ($profile.Count -ne 3 -or @($profile.Values | Where-Object { $_ -ne 'preserved' }).Count) {
        throw 'Uninstall simulation failed.'
    }
}
function Test-InstallerPreflight {
    # Run only standard discovery and costing actions in a state-isolated
    # session. Explicitly prohibit installation, UI prompts and custom code.
    $kind = $installer.GetType()
    $previous = $kind.InvokeMember('UILevel','GetProperty',$null,$installer,$null)
    $session = $null
    try {
        [void]$kind.InvokeMember('UILevel','SetProperty',$null,$installer,@(2))
        $session = Invoke-MsiMethod $installer OpenPackage @($package,1)
        $type = $session.GetType()
        if ($type.InvokeMember('Property','GetProperty',$null,$session,@('ProductCode')) -ne $product) {
            throw 'Installer opened the wrong package.'
        }
        foreach ($step in @('FindRelatedProducts','AppSearch','LaunchConditions','ValidateProductID','CostInitialize','FileCost','CostFinalize')) {
            $result = Invoke-MsiMethod $session DoAction @($step)
            if ($result -ne 1) { throw "Windows Installer preflight failed at $step (action result $result)." }
            if ($step -eq 'AppSearch') {
                $detected = $type.InvokeMember('Property','GetProperty',$null,$session,@('NET48RELEASE'))
                if ($detected -notmatch '^#[0-9]+$' -or [int]$detected.Substring(1) -lt 528040) {
                    throw "AppSearch failed to detect .NET Framework 4.8 or later (got '$detected')."
                }
            }
        }
        $conditions = @((Read-TableRows LaunchCondition).Condition | Where-Object { $_ -like '*NET48RELEASE*' })
        if ($conditions.Count -ne 1) { throw 'Missing .NET launch condition.' }
        foreach ($sample in @('','#461808','#528039','#528040','#534296')) {
            [void]$type.InvokeMember('Property','SetProperty',$null,$session,@('NET48RELEASE',$sample))
            $expected = [int]($sample -in @('#528040','#534296'))
            if ((Invoke-MsiMethod $session EvaluateCondition @($conditions[0])) -ne $expected) {
                throw "Unexpected .NET launch condition result for '$sample'."
            }
        }
        Write-Host "Windows Installer discovery and costing passed. AppSearch found .NET $detected. No installation performed."
    } finally {
        if ($session) { [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($session) }
        [void]$kind.InvokeMember('UILevel','SetProperty',$null,$installer,@([int]$previous))
    }
}
function Test-ClientPackage {
    $db = Invoke-MsiMethod $installer OpenDatabase @($package,0)
    try {
        $actualTables = @(Read-MsiColumn $db 'SELECT `Name` FROM `_Tables`')
        $expectedTables = @($tables.Keys | Where-Object { $_ -ne '_SummaryInformation' })
        if (Compare-Object $expectedTables $actualTables -CaseSensitive) { throw 'Unexpected MSI tables.' }
        if ('Signature' -cnotin $actualTables -or 'CustomAction' -in $actualTables) { throw 'Unsafe or incomplete AppSearch package.' }
        $streams = @(Read-MsiColumn $db 'SELECT `Name` FROM `_Streams`')
        $allowed = @('payload.cab','Icon.AppIcon.ico',([char]5+'SummaryInformation'))
        if (Compare-Object $allowed $streams -CaseSensitive) { throw 'Unexpected embedded streams.' }
        foreach ($table in $tables.Keys) {
            Invoke-MsiMethod $db Export @($table,$audit,($table+'.idt'))
            $expected = Get-Content -LiteralPath $tables[$table]
            if ($table -eq 'Icon') { $expected += ('AppIcon.ico'+[char]9+'AppIcon.ico.ibd') }
            $actual = Get-Content -LiteralPath (Join-Path $audit "$table.idt")
            if (Compare-Object $expected $actual -CaseSensitive) { throw "Readback mismatch in $table." }
        }
        if ((Get-Digest $icon) -ne (Get-Digest (Join-Path $audit 'Icon/AppIcon.ico.ibd'))) { throw 'Icon mismatch.' }
        Export-MsiStream $db 'SELECT `Data` FROM `_Streams` WHERE `Name`=''payload.cab''' (Join-Path $audit 'payload.cab') $cab
    } finally { [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($db) }
    Push-Location $audit
    try {
        $null = New-Item -ItemType Directory -Path 'unpacked'
        # The CAB hash was checked before expansion. Only the two private
        # file identifiers may be extracted, and neither program is launched.
        $null = & "$env:SystemRoot\System32\expand.exe" -R payload.cab '-F:*' unpacked
        if ($LASTEXITCODE -or @(Get-ChildItem -LiteralPath 'unpacked' -Force).Count -ne 2 -or
            (Get-Digest 'unpacked/ClientExe') -ne (Get-Digest $exe) -or
            (Get-Digest 'unpacked/EngineExe') -ne (Get-Digest $engine)) { throw 'CAB check failed.' }
    } finally { Pop-Location }
    Test-ClientLifecycle
    Test-InstallerPreflight
    Write-Host "Verified $($tables.Count) tables/summary, streams, WPF executable, engine and icon. Lifecycle simulation passed."
}

if (!$PrepareOnly) { Assert-ReleaseVersion }
$null = New-Item -ItemType Directory -Path $stage
$installer = New-Object -ComObject WindowsInstaller.Installer
$exe = Join-Path $stage 'ClientExe'
$cab = Join-Path $stage 'payload.cab'
$icon = Join-Path $root 'server/icon.ico'
$engine = Join-Path $stage 'EngineExe'
$buildId = [guid]::NewGuid()
& (Join-Path $PSScriptRoot 'build-native.ps1') -PrepareOnly -TeamUrl $TeamUrl -Version $Version -BuildId $buildId
$built = Join-Path $root ('output/native-build-'+$buildId.ToString('N'))
if ($SigningThumbprint) {
    foreach ($binary in 'GPT-API.exe','GPT-API.Engine.exe') {
        & (Join-Path $PSScriptRoot 'sign-release.ps1') -Path (Join-Path $built $binary) -Thumbprint $SigningThumbprint -TimestampUrl $TimestampUrl
    }
}
Copy-Item -LiteralPath (Join-Path $built 'GPT-API.exe') -Destination $exe
Copy-Item -LiteralPath (Join-Path $built 'GPT-API.Engine.exe') -Destination $engine
$exeSize = (Get-Item -LiteralPath $exe).Length
$engineSize = (Get-Item -LiteralPath $engine).Length
$exeVersion = "$Version.0"
foreach ($inputPath in @($exe,$engine)) {
    if ([Diagnostics.FileVersionInfo]::GetVersionInfo($inputPath).FileVersion -ne $exeVersion) {
        throw "Mismatched file version for $inputPath."
    }
}
Push-Location $stage
try {
    # CAB order matches File.Sequence. The inputs use MSI file identifiers.
    $ddf = @'
.OPTION EXPLICIT
.Set CabinetNameTemplate=payload.cab
.Set DiskDirectoryTemplate=.
.Set MaxDiskSize=0
.Set Compress=ON
.Set CompressionType=MSZIP
.Set Cabinet=ON
ClientExe
EngineExe
'@
    Set-Content -LiteralPath 'payload.ddf' -Encoding ASCII -Value $ddf
    $null = & "$env:SystemRoot\System32\makecab.exe" /F payload.ddf
    if ($LASTEXITCODE -or !(Test-Path -LiteralPath $cab -PathType Leaf)) { throw 'makecab failed.' }
} finally { Pop-Location }
New-ClientTables
New-ClientPackage
$audit = (New-Item -ItemType Directory -Path (Join-Path $stage 'verify')).FullName
Test-ClientPackage
if ($SigningThumbprint) {
    & (Join-Path $PSScriptRoot 'sign-release.ps1') -Path $package -Thumbprint $SigningThumbprint -TimestampUrl $TimestampUrl
    Test-InstallerPreflight
} else {
    Write-Warning 'Unsigned build. Windows may display an unknown publisher or a SmartScreen warning.'
}
$digest = Get-Digest $package
Set-Content -LiteralPath "$package.sha256" -Encoding ASCII -Value "$digest  $name"
if ($PrepareOnly) {
    Write-Host "Verified offline MSI candidate: $package"
} else {
    Assert-ReleaseVersion
    $null = New-Item -ItemType Directory -Force -Path $release
    [IO.File]::Copy($package,$destination,$false)
    [IO.File]::Copy("$package.sha256","$destination.sha256",$false)
    if ((Get-Digest $destination) -ne $digest) { throw 'Published file failed verification.' }
    Write-Host "Team MSI: $destination"
}
Write-Host "SHA256: $digest"
