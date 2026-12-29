# Build the selected-tab browser extension. Never modify browser profiles.
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$directory = Join-Path $root 'browser-extension'
$manifest = Get-Content -Encoding UTF8 -Raw -LiteralPath "$directory/manifest.json" | ConvertFrom-Json
if ($manifest.version -notmatch '^[0-9]+\.[0-9]+\.[0-9]+$') {throw 'Invalid version'}
$names = @('manifest.json','access.mjs','fields.mjs','icon.png','link.mjs','observe.mjs','worker.mjs','popup.html','popup.mjs','popup.css','README.md')
$files = @($names | ForEach-Object { (Resolve-Path -LiteralPath "$directory/$_").Path })
$archive = Join-Path $root "release/GPT-API-Browser-Extension-$($manifest.version).zip"
if ((Test-Path -LiteralPath $archive) -or (Test-Path -LiteralPath "$archive.sha256")) {throw 'Release exists. Bump the extension version first.'}
$tests = @(Get-ChildItem -File -LiteralPath "$directory/tests" -Filter '*.test.mjs' | Select-Object -ExpandProperty FullName)
if (!$tests.Count) {throw 'Missing tests'}
foreach ($file in $files) {
    if ($file.EndsWith('.mjs')) {
        node --check $file
        if ($LASTEXITCODE) {throw "Syntax error in $file"}
    }
}
node --test @tests
if ($LASTEXITCODE) {throw 'Browser extension tests failed'}
$null=New-Item -ItemType Directory -Force -Path "$root/release"
Compress-Archive -LiteralPath $files -DestinationPath $archive
Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip = [IO.Compression.ZipFile]::OpenRead($archive)
try {
    if (Compare-Object $names @($zip.Entries.FullName)) { throw 'Unexpected archive contents' }
    foreach ($entry in $zip.Entries) {
        $stream = $entry.Open()
        try {
            if ((Get-FileHash -InputStream $stream).Hash -ne (Get-FileHash -LiteralPath "$directory/$($entry.FullName)").Hash) {
                throw "Mismatched file $($entry.FullName)"
            }
        } finally { $stream.Dispose() }
    }
} finally { $zip.Dispose() }
$hash = (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash.ToLowerInvariant()
Set-Content -LiteralPath "$archive.sha256" -Encoding Ascii -Value "$hash  $(Split-Path -Leaf $archive)"
Write-Host "$archive  SHA256 $hash"
