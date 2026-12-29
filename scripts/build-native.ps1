<#
.SYNOPSIS
Compile the native x64 Windows client offline. Never starts or installs it.
.DESCRIPTION
-UiOnly builds the WPF app in output/native-ui. -TestUI also defines TEST_UI.
Full builds add the matching Rust engine. The MSI builder requests its own
isolated output folder via -BuildId. No mode writes anything under release/.
#>
[CmdletBinding()]
param(
    [ValidateNotNullOrEmpty()][string]$TeamUrl='https://203.0.113.10:8443',
    [ValidatePattern('\A(0|[1-9][0-9]{0,2})\.(0|[1-9][0-9]{0,2})\.(0|[1-9][0-9]{0,4})\z')][string]$Version='2.1.1',
    [switch]$PrepareOnly,
    [switch]$UiOnly,
    [switch]$TestUI,
    [guid]$BuildId=[guid]::Empty
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$number = [version]$Version
if ($number.Major -gt 255 -or $number.Minor -gt 255 -or $number.Build -gt 65534 -or $number -eq [version]'0.0.0') {
    throw 'Version must be between 0.0.1 and 255.255.65534 for the managed assembly.'
}
if (![Environment]::Is64BitOperatingSystem -or $env:OS -ne 'Windows_NT') { throw 'Use x64 Windows.' }
if ($TestUI) { $UiOnly = $true }
if ($BuildId -ne [guid]::Empty -and ($UiOnly -or !$PrepareOnly)) { throw 'An isolated MSI build needs both executables.' }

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


function Assert-NativeBinary([string]$Path,[switch]$Managed) {
    $bytes = [IO.File]::ReadAllBytes($Path)
    $pe = [BitConverter]::ToInt32($bytes,60)
    if ([BitConverter]::ToUInt16($bytes,0) -ne 0x5A4D -or [BitConverter]::ToUInt32($bytes,$pe) -ne 0x4550 -or
        [BitConverter]::ToUInt16($bytes,$pe+4) -ne 0x8664 -or [BitConverter]::ToUInt16($bytes,$pe+24) -ne 0x20b) {
        throw "Expected an AMD64 PE32+ executable: $Path"
    }
    if ([Diagnostics.FileVersionInfo]::GetVersionInfo($Path).FileVersion -ne "$Version.0") {
        throw "Expected Windows file version $Version.0 in $Path"
    }
    # Managed strings may appear at either byte alignment. Latin-1 is
    # lossless for bytes, including the UTF-16LE origin and embedded images.
    $one = [Text.Encoding]::GetEncoding(28591)
    $raw = $one.GetString($bytes)
    $wideOrigin = $one.GetString([Text.Encoding]::Unicode.GetBytes($origin))
    if ($Managed) {
        if ([Reflection.AssemblyName]::GetAssemblyName($Path).Version -ne [version]"$Version.0" -or
            [BitConverter]::ToUInt16($bytes,$pe+92) -ne 2 -or !$raw.Contains('PresentationFramework') -or
            !$raw.Contains($wideOrigin)) { throw 'Invalid native WPF client, version or origin.' }
        foreach ($file in $pictures) {
            if (!$raw.Contains($file) -or !$raw.Contains($one.GetString([IO.File]::ReadAllBytes((Join-Path $public $file))))) {
                throw "Missing or changed embedded resource: $file"
            }
        }
        foreach ($name in @('WebView2','WebBrowser','Microsoft.Web.WebView2')) {
            if ($raw.Contains($name)) { throw "Web workspace control in WPF executable: $name" }
        }
        if (!$TestUI -and $raw.Contains($one.GetString([Text.Encoding]::Unicode.GetBytes('http://127.0.0.1:19311')))) {
            throw 'Test endpoint leaked into production build.'
        }
        if (!$UiOnly) {
            foreach ($token in @('/api/','--native-engine','GPT-API.Engine.exe')) {
                if (!$raw.Contains($one.GetString([Text.Encoding]::Unicode.GetBytes($token)))) {
                    throw "Missing WPF transport marker: $token"
                }
            }
        }
    } elseif (!$raw.Contains($origin) -or $raw.Contains('TeamWebView2') -or
        [Diagnostics.FileVersionInfo]::GetVersionInfo($Path).FileDescription -ne 'GPT-API Engine') {
        throw 'Expected the fixed-origin Rust operation engine.'
    }
    foreach ($marker in @('__GPT_API_ACTION_REPLY__','__GPT_API_RESOURCE_REPLY__','__GPT_API_RESOURCES__',
            '__GPT_API_DESKTOP__','/__gpt_api_connection__','BAILI_SERVER_URL','connection.json','baili.db')) {
        if ($raw.Contains($marker) -or $raw.Contains($one.GetString([Text.Encoding]::Unicode.GetBytes($marker)))) {
            throw "Unexpected legacy workspace marker: $marker"
        }
    }
}

$origin = Get-GptTeamOrigin $TeamUrl
$framework = Join-Path $env:SystemRoot 'Microsoft.NET\Framework64\v4.0.30319'
$compiler = Join-Path $framework 'csc.exe'
$netRelease = (Get-ItemProperty -LiteralPath 'HKLM:\SOFTWARE\Microsoft\NET Framework Setup\NDP\v4\Full' -Name Release).Release
if ($netRelease -lt 528040 -or !(Test-Path -LiteralPath $compiler -PathType Leaf)) { throw '.NET Framework 4.8 or later is required.' }
$source = Join-Path $root desktop
$public = Join-Path $root 'client/public'
$pictures = @('miku-welcome.png','miku-icon.png','miku-chat.png')
$files = @(Get-ChildItem -LiteralPath $source -Filter '*.cs' -File | Sort-Object Name)
if (!$files.Count) { throw "No C# files found in $source" }
foreach ($file in $files) {
    $text = [IO.File]::ReadAllText($file.FullName)
    if ($text -match '\b(?:GetAsync|GetStringAsync|GetStreamAsync|DownloadString|Navigate|GetByteArrayAsync|SendAsync|WebRequest\.Create)\s*\(\s*(?:(?:(?:Build\.)?Origin|Server)\s*\+\s*)?"/?"\s*[,)]' -or
        $text -match '\b(?:GetAsync|GetStringAsync|Navigate|DownloadString|WebRequest\.Create)\s*\(\s*(?:Build\.Origin|Server)\s*[,)]' -or
        $text -match '\bHttpRequestMessage\s*\([^,]*,\s*(?:Build\.Origin|Server)\s*(?:\+\s*"/?"\s*)?\)') {
        throw "Direct request to workspace root in $($file.Name). Use the /api/ endpoints."
    }
}
$out = Join-Path $root 'output/native-ui'
if ($BuildId -ne [guid]::Empty) { $out = Join-Path $root ('output/native-build-'+$BuildId.ToString('N')) }
$null = New-Item -ItemType Directory -Path $out -Force
$generated = Join-Path $out 'Build.g.cs'
$ui = Join-Path $out 'GPT-API.exe'
$engine = Join-Path $out 'GPT-API.Engine.exe'
$metadata = @"
using System.Reflection;
[assembly: AssemblyTitle("GPT-API")]
[assembly: AssemblyProduct("GPT-API")]
[assembly: AssemblyCompany("GPT-API")]
[assembly: AssemblyVersion("$Version.0")]
[assembly: AssemblyFileVersion("$Version.0")]
[assembly: System.Runtime.Versioning.TargetFramework(".NETFramework,Version=v4.8")]
namespace GptApi {
    internal static class Build {
        public const string Origin = "$origin";
        public const string Version = "$Version";
    }
}
"@
[IO.File]::WriteAllText($generated,$metadata,[Text.Encoding]::UTF8)
$references = @('System','System.Core','System.Xml','System.Xml.Linq','System.Web','System.Web.Extensions',
    'System.Configuration','System.Net.Http','System.Security','System.IO.Compression','System.IO.Compression.FileSystem',
    'System.Windows.Forms','System.Drawing','System.Xaml','System.Runtime.Serialization','System.Data','Microsoft.CSharp',
    'WPF\PresentationFramework','WPF\PresentationCore','WPF\WindowsBase','WPF\WindowsFormsIntegration',
    'WPF\ReachFramework','WPF\System.Printing','WPF\System.Windows.Presentation','WPF\UIAutomationProvider','WPF\UIAutomationTypes')
$options = @('/nologo','/noconfig','/optimize+','/debug-','/platform:x64','/target:winexe','/langversion:5',
    '/codepage:65001','/main:GptApi.Shell',"/out:$ui",('/win32icon:'+(Join-Path $root 'server/icon.ico')))
if ($TestUI) { $options += '/define:TEST_UI' }
foreach ($reference in $references) { $options += '/reference:'+(Join-Path $framework ($reference+'.dll')) }
foreach ($picture in $pictures) { $options += '/resource:'+(Join-Path $public $picture)+','+$picture }
$options += '/resource:' + (Join-Path $root 'server/models.json') + ',models.json'
$options += $generated
$options += @($files | ForEach-Object { $_.FullName })
& $compiler @options
if ($LASTEXITCODE) { throw 'Native WPF build failed.' }
Assert-NativeBinary $ui -Managed
Write-Host "Verified x64 WPF client: $ui"
if ($UiOnly) { return }

# LLVM may inline the short command flag as machine instructions. Check
# the entry point in source, and the fixed origin and PE role on disk.
if (![IO.File]::ReadAllText((Join-Path $root 'server/src/desktop.rs')).Contains('"--native-engine"')) {
    throw 'The Rust entry point does not require the native engine flag.'
}
$previousOrigin = $env:GPT_API_TEAM_ORIGIN
$previousVersion = $env:GPT_API_MSI_VERSION
Push-Location $root
try {
    $env:GPT_API_TEAM_ORIGIN = $origin
    $env:GPT_API_MSI_VERSION = $Version
    $target = Join-Path $root 'output/team-target'
    $common = @('--locked','--offline','--features','team-desktop','--bin','Baili','--release',
        '--target-dir',$target,'--target','x86_64-pc-windows-msvc')
    cargo test @common
    if ($LASTEXITCODE) { throw 'Rust engine tests failed.' }
    cargo build @common
    if ($LASTEXITCODE) { throw 'Rust engine build failed.' }
    Copy-Item -LiteralPath (Join-Path $target 'x86_64-pc-windows-msvc/release/Baili.exe') -Destination $engine -Force
    Assert-NativeBinary $engine
    Write-Host "Verified x64 Rust engine: $engine"
} finally {
    [Environment]::SetEnvironmentVariable('GPT_API_TEAM_ORIGIN',$previousOrigin,'Process')
    [Environment]::SetEnvironmentVariable('GPT_API_MSI_VERSION',$previousVersion,'Process')
    Pop-Location
}
