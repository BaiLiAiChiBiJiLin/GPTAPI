# Compatibility entry point. The native MSI always needs the UI and the Rust engine.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string]$TeamUrl,
    [Parameter(Mandatory)][ValidatePattern('\A(0|[1-9][0-9]{0,2})\.(0|[1-9][0-9]{0,2})\.(0|[1-9][0-9]{0,4})\z')][string]$Version,
    [switch]$PrepareOnly,
    [string]$SigningThumbprint,
    [string]$TimestampUrl
)
$ErrorActionPreference = 'Stop'
& (Join-Path $PSScriptRoot 'package-native.ps1') @PSBoundParameters
