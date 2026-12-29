<#
.SYNOPSIS
Check the live team site against a local client build. No credentials or model calls.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$TeamUrl,
    [string]$ClientDist = (Join-Path $PSScriptRoot '../client/dist')
)
$ErrorActionPreference = 'Stop'
if ($TeamUrl -cnotmatch '\Ahttps://[a-zA-Z0-9.-]+(:[0-9]+)?/?\z' -or
    ![Uri]::IsWellFormedUriString($TeamUrl, [UriKind]::Absolute)) {
    throw 'Use the root HTTPS team URL with no credentials.'
}
$origin = $TeamUrl.TrimEnd('/')
$indexFile = Join-Path $ClientDist 'index.html'
$localIndex = Get-Content -Raw -Encoding UTF8 -LiteralPath $indexFile
$assets = @(Get-ChildItem -File -LiteralPath (Join-Path $ClientDist 'assets') |
    Where-Object { $_.Name -cmatch '\.(m?js|css)$' })
$entry = @($assets | Where-Object { $_.Name -clike 'index-*.js' -and $localIndex.Contains('/assets/' + $_.Name) })
$assistant = @($assets | Where-Object { $_.Name -clike 'Computer-*.js' })
$automation = @($assets | Where-Object { $_.Name -clike 'AutomationPanel-*.js' })
if ($entry.Count -ne 1 -or $assistant.Count -ne 1 -or $automation.Count -ne 1) {
    throw 'Expected index, Computer and AutomationPanel bundles. Rebuild the client in a clean output directory.'
}
Add-Type -AssemblyName System.Net.Http
$handler = [System.Net.Http.HttpClientHandler]::new()
$handler.AllowAutoRedirect = $false
$handler.UseCookies = $false
$client = [System.Net.Http.HttpClient]::new($handler)
$sha = [System.Security.Cryptography.SHA256]::Create()
try {
    $client.Timeout = [TimeSpan]::FromSeconds(15)
    $client.DefaultRequestHeaders.Add('Cache-Control', 'no-cache')
    $session = $client.GetStringAsync("$origin/api/session").GetAwaiter().GetResult() | ConvertFrom-Json
    if ($session.initialized -ne $true -or $session.setup_code_required -eq $true -or $null -ne $session.user) {
        throw 'Unexpected public session. Verify the service and first-run protection.'
    }
    Write-Host "Anonymous session OK. Models: $($session.models.Count). OpenAI Admin: $($session.openai_admin)."
    $indexBytes = $client.GetByteArrayAsync("$origin/").GetAwaiter().GetResult()
    $index = [Text.Encoding]::UTF8.GetString($indexBytes)
    if (!$index.Contains('/assets/' + $entry[0].Name)) {
        throw "Release mismatch. Expected $($entry[0].Name) at $origin/."
    }
    $indexHash = [BitConverter]::ToString($sha.ComputeHash($indexBytes)).Replace('-', '')
    if ($indexHash -ne (Get-FileHash -LiteralPath $indexFile -Algorithm SHA256).Hash) {
        throw 'SHA-256 mismatch for index.html'
    }
    Write-Host "Verified index.html SHA-256 $indexHash"
    foreach ($asset in $assets) {
        $bytes = $client.GetByteArrayAsync("$origin/assets/$($asset.Name)").GetAwaiter().GetResult()
        $hash = [BitConverter]::ToString($sha.ComputeHash($bytes)).Replace('-', '')
        if ($hash -ne (Get-FileHash -LiteralPath $asset.FullName -Algorithm SHA256).Hash) {
            throw "SHA-256 mismatch for $($asset.Name)"
        }
        Write-Host "Verified $($asset.Name) SHA-256 $hash"
    }
} finally {
    $sha.Dispose()
    $client.Dispose()
}
