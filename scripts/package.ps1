param([string]$TeamUrl)
$ErrorActionPreference = 'Stop'
$folder = (Resolve-Path (Join-Path $PSScriptRoot '../release')).Path
# Explicit allow-list: never zip a live directory containing configuration or credentials.
$files = 'GPT-API.exe','GPT-API-server.exe','README.md','.env.example','models.example.json' |
    ForEach-Object { Join-Path $folder $_ }
if ($TeamUrl) {
    if ($TeamUrl -notmatch '^https://[^@/?#\\%\s]+/?$' -or
        ![Uri]::IsWellFormedUriString($TeamUrl, [UriKind]::Absolute) -or
        ([Uri]$TeamUrl).Port -eq 0) {
        throw 'TeamUrl must be a trusted HTTPS origin, without credentials, path, query or fragment.'
    }
    $team = Join-Path $folder 'team.json'
    $config = @{url=([Uri]$TeamUrl).GetLeftPart([UriPartial]::Authority)} | ConvertTo-Json -Compress
    if ((Test-Path -LiteralPath $team) -and ([IO.File]::ReadAllText($team).Trim() -ne $config)) {
        throw 'Existing team.json differs. Preserve it and choose the intended team before creating this package.'
    }
    [IO.File]::WriteAllText($team, $config, [Text.UTF8Encoding]::new($false))
    $files += $team
}
$zip = Join-Path $folder 'GPT-API-Windows-x64.zip'
Compress-Archive -LiteralPath $files -DestinationPath $zip -CompressionLevel Optimal -Force
$hashes = foreach ($file in ($files + $zip)) {
    $digest = Get-FileHash -LiteralPath $file -Algorithm SHA256
    '{0}  {1}' -f $digest.Hash.ToLowerInvariant(), (Split-Path $file -Leaf)
}
Set-Content -LiteralPath (Join-Path $folder 'GPT-API-SHA256SUMS.txt') -Value $hashes -Encoding ASCII
