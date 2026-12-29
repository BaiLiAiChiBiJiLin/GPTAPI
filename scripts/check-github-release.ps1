<#
.SYNOPSIS
Verify the public GPT-API update source and the Windows release without logging in.
.DESCRIPTION
Verifies exactly one MSI and checksum against the local release directory.
-Download additionally downloads both assets into a fresh output directory.
This script never starts the installer, creates a release or uses Git credentials.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^(0|[1-9][0-9]{0,2})\.(0|[1-9][0-9]{0,2})\.(0|[1-9][0-9]{0,4})$')][string]$Version,
    [switch]$Download
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$repo = 'BaiLiAiChiBiJiLin/GPTAPI'
$root = Split-Path -Parent $PSScriptRoot
$name = "GPT-API-$Version-x64.msi"
$local = Join-Path $root "release/$name"
$headers = @{ 'User-Agent'='GPT-API-Updater'; Accept='application/vnd.github+json' }
$expected = (Get-FileHash -LiteralPath $local -Algorithm SHA256).Hash.ToLowerInvariant()
$checksum = (Get-Content -LiteralPath "$local.sha256" -Raw).Trim()
if ($checksum -cnotmatch ('^'+$expected+'\s+'+[regex]::Escape($name)+'$')) { throw 'Local checksum mismatch.' }
$latest = Invoke-RestMethod -Uri "https://api.github.com/repos/$repo/releases/latest" -Headers $headers -Method Get -MaximumRedirection 0 -TimeoutSec 30
if ($latest.draft -or $latest.prerelease -or $latest.tag_name -cne "v$Version" -or $latest.assets.Count -ne 2 -or
    $latest.html_url -cne "https://github.com/$repo/releases/tag/v$Version") { throw 'Unexpected latest public release.' }
Write-Output "Anonymous latest release verified: $($latest.html_url)"
if ($Download) {
    $dest = Join-Path $root ('output/release-check-'+[guid]::NewGuid().ToString('N'))
    $null = New-Item -ItemType Directory -Path $dest
}
foreach ($filename in @($name, "$name.sha256")) {
    $asset = @($latest.assets | Where-Object { $_.name -ceq $filename })
    $source = Get-Item -LiteralPath (Join-Path $root "release/$filename")
    $hash = (Get-FileHash -LiteralPath $source.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    $url = "https://github.com/$repo/releases/download/v$Version/$filename"
    if ($asset.Count -ne 1 -or $asset[0].state -cne 'uploaded' -or $asset[0].size -ne $source.Length -or
        $asset[0].browser_download_url -cne $url -or $asset[0].digest -cne "sha256:$hash") { throw "Unverified asset $filename" }
    if ($Download) {
        $target = Join-Path $dest $filename
        Invoke-WebRequest -Uri $url -UseBasicParsing -OutFile $target -MaximumRedirection 3 -TimeoutSec 120
        if ((Get-FileHash -LiteralPath $target -Algorithm SHA256).Hash -ne $hash) { throw "Download mismatch for $filename" }
        Write-Output "Anonymous download verified: $filename $hash"
    } else {
        Write-Output "Verified asset: $filename $hash"
    }
}
