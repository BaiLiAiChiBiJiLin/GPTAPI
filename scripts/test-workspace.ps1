# Windows PowerShell has the same .NET Framework as the native WPF program.
# The optional test entry builds a visual tree in memory and renders it to PNG.
[CmdletBinding()]
param([string]$Version='2.1.1')
$ErrorActionPreference='Stop'
$root=Split-Path -Parent $PSScriptRoot
if ($PSVersionTable.PSEdition -ne 'Desktop') {
    & powershell.exe -NoProfile -NonInteractive -STA -File $PSCommandPath -Version $Version
    if($LASTEXITCODE){throw 'WPF workspace test failed'}
    return
}
& (Join-Path $PSScriptRoot 'build-native.ps1') -Version $Version -TestUI
Add-Type -AssemblyName PresentationFramework
$directory=Join-Path $root 'output/native-ui'
$assembly=[Reflection.Assembly]::LoadFrom((Join-Path $directory 'GPT-API.exe'))
$test=$assembly.GetType('GptApi.Shell').GetMethod('CheckWorkspace')
if(!$test){throw 'Offline test method missing'}
try {
    $test.Invoke($null,@($directory.PSObject.BaseObject))
    Write-Output "Verified offline desktop and key workflows. Previews: $directory"
} catch { throw $_.Exception.GetBaseException().ToString() }
