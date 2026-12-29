param([switch]$SkipInstall, [string]$TeamUrl, [switch]$SkipWeb)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
Push-Location $root
try {
    if (!$SkipWeb) {
        if (!$SkipInstall -or !(Test-Path -LiteralPath 'client/node_modules')) {
            npm.cmd ci --prefix client --no-audit --no-fund
            if ($LASTEXITCODE) { throw 'npm ci failed' }
        }
        npm.cmd run build --prefix client
        if ($LASTEXITCODE) { throw 'Web build failed' }
    }
    if (!(Test-Path -LiteralPath 'client/dist/index.html')) { throw 'Build the web UI before using -SkipWeb.' }
    cargo build --release --locked --features desktop --bins
    if ($LASTEXITCODE) { throw 'Rust build failed' }
    $target = (cargo metadata --format-version=1 --no-deps --locked | ConvertFrom-Json).target_directory
    $folder = New-Item -ItemType Directory -Path release -Force
    Copy-Item -LiteralPath (Join-Path $target 'release/Baili.exe') -Destination (Join-Path $folder.FullName 'GPT-API.exe') -Force
    Copy-Item -LiteralPath (Join-Path $target 'release/baili-server.exe') -Destination (Join-Path $folder.FullName 'GPT-API-server.exe') -Force
    Copy-Item -LiteralPath '.env.example','README.md' -Destination $folder.FullName -Force
    Copy-Item -LiteralPath 'server/models.json' -Destination (Join-Path $folder.FullName 'models.example.json') -Force
    & (Join-Path $PSScriptRoot 'package.ps1') -TeamUrl $TeamUrl
    Write-Host "Windows x64 -> $($folder.FullName)"
} finally { Pop-Location }
