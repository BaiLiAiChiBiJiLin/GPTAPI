$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '..')
try {
    if (!(Test-Path -LiteralPath 'client/node_modules')) {
        npm.cmd ci --prefix client --no-audit --no-fund
        if ($LASTEXITCODE) { throw 'npm ci failed' }
    }
    npm.cmd test --prefix client
    if ($LASTEXITCODE) { throw 'Client tests failed' }
    npm.cmd run build --prefix client
    if ($LASTEXITCODE) { throw 'Web build failed' }
    cargo fmt --all --check
    if ($LASTEXITCODE) { throw 'cargo fmt failed' }
    cargo check --locked --all-targets --features desktop
    if ($LASTEXITCODE) { throw 'cargo check failed' }
    cargo test --locked --features desktop
    if ($LASTEXITCODE) { throw 'cargo test failed' }
} finally { Pop-Location }
