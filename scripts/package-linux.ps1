# Assemble only the Linux server and reviewed deployment assets. No upload.
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$out = Join-Path $root 'release/Linux-x64'
$package = Join-Path $root 'release/GPT-API-Linux-x64.tar.gz'
$manifest = Join-Path $root 'output/linux-tools/package.mtree'
$files = 'install.sh', 'gpt-api.service', 'apache.conf.example', 'nginx.conf.example', 'README.md'
$utf8 = [Text.UTF8Encoding]::new($false, $true)
if (!(Test-Path -LiteralPath "$out/gpt-api-server" -PathType Leaf)) {
    throw 'Linux server missing. Run scripts/build-linux.ps1 first.'
}
New-Item -ItemType Directory -Force -Path (Split-Path -Parent $manifest) | Out-Null
# Windows bsdtar's mtree input records POSIX permissions explicitly even on NTFS.
$entries = @('#mtree', 'gpt-api-server type=file uid=0 gid=0 mode=0755 contents=gpt-api-server')
foreach ($name in $files) {
    $content = [IO.File]::ReadAllText((Join-Path $root "deploy/$name"), $utf8)
    [IO.File]::WriteAllText((Join-Path $out $name), ($content -replace "\r\n?", "`n"), $utf8)
    $mode = if ($name -eq 'install.sh') { '0755' } else { '0644' }
    $entries += "$name type=file uid=0 gid=0 mode=$mode contents=$name"
}
Set-Content -LiteralPath $manifest -Value $entries -Encoding Ascii
Push-Location $out
try {
    tar.exe -czf "$package.part" --format ustar "@$manifest"
    if ($LASTEXITCODE) { throw 'Failed to assemble Linux package' }
    $actual = tar.exe -tzf "$package.part"
    if ($LASTEXITCODE -or (Compare-Object (@('gpt-api-server') + $files) $actual)) {
        throw 'Linux package contains unexpected entries'
    }
    Move-Item -LiteralPath "$package.part" -Destination $package -Force
    $hash = (Get-FileHash -LiteralPath $package -Algorithm SHA256).Hash.ToLowerInvariant()
    Set-Content -LiteralPath "$package.sha256" -Encoding Ascii -Value "$hash  $(Split-Path -Leaf $package)"
    Write-Host "$package  SHA256 $hash"
} finally { Pop-Location }
