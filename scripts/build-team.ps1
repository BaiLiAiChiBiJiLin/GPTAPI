<#
.SYNOPSIS
Build a Windows x64 client for one initialized GPT-API HTTPS workspace.
.DESCRIPTION
-OfflineTest uses team.invalid and cached Rust dependencies only.
-PrepareOnly -TeamUrl validates syntax and compiles to output/native-ui
without contacting the site, launching the GUI or creating a release.
-CheckOnly -TeamUrl checks HTTPS and the API first-run protection
without using credentials, compiling the client or writing a release.
Use -TeamUrl with -Version for a verified MSI release. Only the MSI and its checksum are distributed.
#>
[CmdletBinding(DefaultParameterSetName='Release')]
param(
    [Parameter(Mandatory, ParameterSetName='Release')]
    [Parameter(Mandatory, ParameterSetName='Prepare')]
    [Parameter(Mandatory, ParameterSetName='Check')]
    [ValidateNotNullOrEmpty()][string]$TeamUrl,
    [Parameter(ParameterSetName='Release')]
    [ValidateNotNullOrEmpty()][string]$Version,
    [Parameter(Mandatory, ParameterSetName='Prepare')][switch]$PrepareOnly,
    [Parameter(Mandatory, ParameterSetName='Check')][switch]$CheckOnly,
    [Parameter(Mandatory, ParameterSetName='Test')][switch]$OfflineTest
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path

function Get-GptTeamOrigin([string]$Address) {
    # Reject userinfo, paths, query strings, escapes and path normalization
    # before passing the address to System.Uri.
    if ($Address -cnotmatch '\Ahttps://(?:[A-Za-z0-9.-]+|\[[A-Fa-f0-9:]+\])(?::[0-9]{1,5})?/?\z' -or
        $Address.Length -gt 1024 -or ![Uri]::IsWellFormedUriString($Address, [UriKind]::Absolute)) {
        throw 'Specify an HTTPS root URL with no credentials, path, query or fragment.'
    }
    $uri = [Uri]$Address
    $domain = $uri.DnsSafeHost
    $origin = $uri.GetLeftPart([UriPartial]::Authority)
    $entered = $Address.TrimEnd('/')
    if (($entered -ne $origin -and !($uri.IsDefaultPort -and $entered -eq ($origin + ':443'))) -or
        $uri.Port -eq 0 -or $uri.IsLoopback -or $domain -in @('::','0.0.0.0') -or
        $domain -match '(^|\.)(localhost|invalid|test|example|example\.(com|net|org))$' -or
        ($uri.HostNameType -eq [UriHostNameType]::Dns -and $domain -match '(^-|-$|^\.|\.$|\.\.|\.-|-\.)')) {
        throw 'Use the actual non-loopback HTTPS origin, not a local or example address.'
    }
    return $origin
}

function Get-GptTeamInstance([string]$SessionJson, [switch]$AllowSetup) {
    try { $session = ConvertFrom-Json -InputObject $SessionJson -ErrorAction Stop }
    catch { throw 'The workspace session response was not valid JSON.' }
    if ($session.instance_id -isnot [string] -or $session.instance_id -notmatch '^[a-f0-9]{8}(-[a-f0-9]{4}){3}-[a-f0-9]{12}$' -or
        $session.models -isnot [array] -or $null -ne $session.user -or $null -ne $session.csrf -or
        $session.initialized -isnot [bool] -or $session.setup_code_required -isnot [bool] -or
        $session.initialized -eq $session.setup_code_required) {
        throw 'Unexpected public session response. Verify the GPT-API deployment.'
    }
    if (!$session.initialized) {
        if ($AllowSetup) { return $null }
        throw 'The administrator must finish the first HTTPS setup before distribution.'
    }
    return $session.instance_id
}

function Confirm-GptTeamSite([string]$Origin, [switch]$AllowSetup) {
    Add-Type -AssemblyName System.Net.Http
    $handler = [Net.Http.HttpClientHandler]::new()
    $handler.AllowAutoRedirect = $false
    $handler.UseCookies = $false
    $handler.UseDefaultCredentials = $false
    $client = [Net.Http.HttpClient]::new($handler)
    try {
        $client.Timeout = [TimeSpan]::FromSeconds(12)
        $client.MaxResponseContentBufferSize = 262144
        $client.DefaultRequestHeaders.Add('Cache-Control', 'no-cache')
        $reply = $client.GetAsync($Origin + '/api/session').GetAwaiter().GetResult()
        try {
            if ([int]$reply.StatusCode -ne 200 -or $reply.Content.Headers.ContentType.MediaType -ne 'application/json') {
                throw 'The team API did not return a valid session response.'
            }
            return Get-GptTeamInstance ($reply.Content.ReadAsStringAsync().GetAwaiter().GetResult()) -AllowSetup:$AllowSetup
        } finally { $reply.Dispose() }
    } finally { $client.Dispose() }
}

function Assert-GptTeamBinary([string]$Path, [string]$Origin) {
    $content = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($Path))
    if (!$content.Contains($Origin)) { throw 'The pinned team origin was not found in the executable.' }
    foreach ($marker in @('__GPT_API_DESKTOP__','/__gpt_api_connection__','BAILI_SERVER_URL','connection.json','baili.db')) {
        if ($content.Contains($marker)) { throw 'Unexpected general-purpose desktop executable. Aborting.' }
    }
}

$previous = [Environment]::GetEnvironmentVariable('GPT_API_TEAM_ORIGIN','Process')
Push-Location $root
try {
    if ($OfflineTest) {
        $origin = 'https://team.invalid'
        foreach ($bad in @('http://team.invalid','https://team.invalid','https://team.invalid/?id=1',
                           'https://user@team.invalid','https://127.0.0.1:9151','https://team.invalid/path')) {
            $rejected = $false
            try { $null = Get-GptTeamOrigin $bad } catch { $rejected = $true }
            if (!$rejected) { throw "Invalid release address accepted: $bad" }
        }
        $json = '{"instance_id":"b7ca7ce8-4956-4ca8-9ce1-433293fae514","initialized":true,"setup_code_required":false,"models":[],"user":null,"csrf":null}'
        $null = Get-GptTeamInstance $json
        $pending = $json.Replace('"initialized":true,"setup_code_required":false','"initialized":false,"setup_code_required":true')
        if ($null -ne (Get-GptTeamInstance $pending -AllowSetup)) { throw 'Setup status check failed.' }
        $rejected = $false
        try { $null = Get-GptTeamInstance $pending } catch { $rejected = $true }
        if (!$rejected) { throw 'Uninitialized workspace accepted for release.' }
        $rejected = $false
        try { $null = Get-GptTeamInstance ($json.Replace('true','false')) -AllowSetup } catch { $rejected = $true }
        if (!$rejected) { throw 'Missing setup protection accepted.' }
    } else {
        $origin = Get-GptTeamOrigin $TeamUrl
        if ($CheckOnly) {
            try { $instance = Confirm-GptTeamSite $origin -AllowSetup }
            catch { throw "Cannot verify GPT-API at $origin. $($_.Exception.GetBaseException().Message)" }
            if ($instance) { Write-Host "HTTPS OK. Administrator initialized. $origin" }
            else { Write-Host "HTTPS OK. Administrator setup required. $origin" }
            return
        }
        if ($PrepareOnly) {
            & (Join-Path $PSScriptRoot 'build-native.ps1') -TeamUrl $origin -PrepareOnly
            return
        }
        if (!$Version) { throw 'Supply the next MSI version with -Version, e.g. 2.0.1.' }
        $instance = Confirm-GptTeamSite $origin
        & (Join-Path $PSScriptRoot 'package-native.ps1') -TeamUrl $origin -Version $Version
        if ((Confirm-GptTeamSite $origin) -cne $instance) {
            throw 'The API instance changed during the build. Do not distribute the MSI.'
        }
        return
    }
    $env:GPT_API_TEAM_ORIGIN = $origin
    $common = @('--locked','--offline','--features','team-desktop','--bin','Baili')
    cargo test @common
    if ($LASTEXITCODE) { throw 'Rust engine tests failed.' }
    cargo build @common
    if ($LASTEXITCODE) { throw 'Offline team build failed.' }
    $target = (cargo metadata --offline --locked --format-version=1 --no-deps | ConvertFrom-Json).target_directory
    Assert-GptTeamBinary (Join-Path $target 'debug/Baili.exe') $origin
    & (Join-Path $PSScriptRoot 'build-native.ps1') -UiOnly
    Write-Host 'Offline test passed. No distribution package was created.'
} finally {
    [Environment]::SetEnvironmentVariable('GPT_API_TEAM_ORIGIN',$previous,'Process')
    Pop-Location
}
