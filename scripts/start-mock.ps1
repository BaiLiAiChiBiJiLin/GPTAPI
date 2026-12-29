# Local-only mock. The test binary cannot dispatch to OpenAI.
param([switch]$SkipBuild, [ValidateRange(1024,65535)][int]$Port = 19151)
$ErrorActionPreference = 'Stop'
Push-Location (Split-Path -Parent $PSScriptRoot)
$vars = @('OPENAI_API_KEY', 'GPT_API_SETUP_CODE', 'GPT_API_VAULT_KEY_FILE', 'GPT_API_OPENAI_ADMIN_KEY_FILE', 'GPT_API_OPENAI_PROJECT_ID', 'BAILI_ORIGIN', 'BAILI_MODELS', 'BAILI_ENV_FILE', 'BAILI_DATA_DIR')
$vars += 'GPT_API_MOCK_PORT'
$previous = @{}
try {
    foreach ($name in $vars) {
        $previous[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
        [Environment]::SetEnvironmentVariable($name, $null, 'Process')
    }
    if (-not $SkipBuild) {
        npm.cmd run build --prefix client
        if ($LASTEXITCODE) { throw 'Client build failed' }
    }
    if (-not (Test-Path -LiteralPath client/dist/index.html)) { throw 'Build the client first.' }
    $env:GPT_API_MOCK_PORT = "$Port"
    Write-Host "Open http://127.0.0.1:$Port/ when the test service is ready. Use test credentials only. Ctrl+C to stop."
    cargo test --offline --locked -p baili --lib gateway::tests::mock_ui -- --ignored --exact --nocapture
    if ($LASTEXITCODE) { throw 'Local demo failed' }
} finally {
    foreach ($name in $previous.Keys) {
        [Environment]::SetEnvironmentVariable($name, $previous[$name], 'Process')
    }
    Pop-Location
}
