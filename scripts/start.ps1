param([switch]$Desktop)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$previous = $env:BAILI_ENV_FILE
Push-Location $root
try {
    if (!(Test-Path -LiteralPath 'client/node_modules')) {
        npm.cmd ci --prefix client --no-audit --no-fund
        if ($LASTEXITCODE) { throw 'npm ci failed' }
    }
    npm.cmd run build --prefix client
    if ($LASTEXITCODE) { throw 'Web build failed' }
    $env:BAILI_ENV_FILE = Join-Path $root '.env'
    if ($Desktop) { cargo run --locked --features desktop --bin Baili }
    else { cargo run --locked --bin baili-server }
    if ($LASTEXITCODE) { throw 'Startup failed' }
} finally {
    $env:BAILI_ENV_FILE = $previous
    Pop-Location
}
