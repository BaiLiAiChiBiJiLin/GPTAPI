# Cross-build the standalone Linux server from x64 Windows. No rustup target
# installation, machine-wide PATH changes, remote login or upload.
param([switch]$SkipWeb, [switch]$SkipPackage)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$target = 'x86_64-unknown-linux-musl'
$tools = Join-Path $root 'output/linux-tools'
$build = Join-Path $root 'output/linux-target'
$out = Join-Path $root 'release/Linux-x64'
$old = @{}

function Set-GptBuildVariable([string]$Name, [string]$Value) {
    $old[$Name] = [Environment]::GetEnvironmentVariable($Name, 'Process')
    [Environment]::SetEnvironmentVariable($Name, $Value, 'Process')
}

function Expand-GptBuildTool([string]$Url, [string]$Sha256, [string]$Required) {
    $file = Join-Path $tools ([IO.Path]::GetFileName($Url))
    if (!(Test-Path -LiteralPath $file) -or (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash -ne $Sha256) {
        curl.exe --fail --silent --show-error --location --proto '=https' --proto-redir '=https' --retry 3 --output "$file.part" $Url
        if ($LASTEXITCODE -or (Get-FileHash -LiteralPath "$file.part" -Algorithm SHA256).Hash -ne $Sha256) {
            throw "Download or checksum failure for $Url"
        }
        Move-Item -LiteralPath "$file.part" -Destination $file -Force
    }
    if (!(Test-Path -LiteralPath $Required) -or !(Test-Path -LiteralPath "$file.ready")) {
        tar.exe -xf $file -C $tools
        if ($LASTEXITCODE -or !(Test-Path -LiteralPath $Required)) { throw "Cannot extract $file" }
        Set-Content -LiteralPath "$file.ready" -Value $Sha256 -Encoding Ascii
    }
}

Push-Location $root
try {
    if (!$SkipWeb) {
        npm.cmd ci --prefix client --no-audit --no-fund
        if ($LASTEXITCODE) { throw 'npm ci failed' }
        npm.cmd run build --prefix client
        if ($LASTEXITCODE) { throw 'Web build failed' }
    }
    if (!(Test-Path -LiteralPath 'client/dist/index.html')) { throw 'Build the web UI before using -SkipWeb.' }
    New-Item -ItemType Directory -Force -Path $tools, $out | Out-Null
    $hostRoot = rustc --print sysroot
    $linker = Join-Path $hostRoot 'lib/rustlib/x86_64-pc-windows-msvc/bin/rust-lld.exe'
    if (!(Test-Path -LiteralPath $linker)) { throw 'Requires x64 MSVC Rust from rustup.' }
    $sysroot = $hostRoot
    if (!(Test-Path -LiteralPath "$sysroot/lib/rustlib/$target/lib/self-contained/libc.a")) {
        # Use the local toolchain's signed distribution manifest for exact
        # rustc/std version matching. Keep the target in the workspace.
        $manifest = Get-Content -LiteralPath "$hostRoot/lib/rustlib/multirust-channel-manifest.toml" -Raw
        $section = [regex]::Match($manifest, '(?ms)^\[pkg\.rust-std\.target\.x86_64-unknown-linux-musl\]\s*(.*?)(?=^\[)').Groups[1].Value
        $stdUrl = [regex]::Match($section, '(?m)^xz_url = "(https://static\.rust-lang\.org/dist/[^"]+)"').Groups[1].Value
        $stdHash = [regex]::Match($section, '(?m)^xz_hash = "([a-f0-9]{64})"').Groups[1].Value
        if (!$stdUrl -or !$stdHash) { throw 'Missing Linux musl target in rustup manifest.' }
        $archiveRoot = [IO.Path]::GetFileName($stdUrl) -replace '\.tar\.xz$', ''
        $sysroot = Join-Path $tools "$archiveRoot/rust-std-$target"
        Expand-GptBuildTool $stdUrl $stdHash "$sysroot/lib/rustlib/$target/lib/self-contained/libc.a"
    }
    # Pin the official Zig archive from https://ziglang.org/download/index.json.
    $zig = Join-Path $tools 'zig-x86_64-windows-0.14.1'
    Expand-GptBuildTool 'https://ziglang.org/download/0.14.1/zig-x86_64-windows-0.14.1.zip' '554f5378228923ffd558eac35e21af020c73789d87afeabf4bfd16f2e6feed2c' "$zig/zig.exe"
    Set-GptBuildVariable 'Path' "$zig;$env:Path"
    Set-GptBuildVariable 'ZIG_GLOBAL_CACHE_DIR' "$tools/zig-cache"
    Set-GptBuildVariable 'ZIG_LOCAL_CACHE_DIR' "$tools/zig-local-cache"
    # cc-rs probes CC with -E and may append a Clang triple containing
    # "unknown". Zig expects a three-part triple even during those probes.
    $wrapper = Join-Path $tools 'zigcc'
    $source = @'
use std::{env, process::{Command, exit}};
fn main() {
    let args = env::args_os().skip(1).filter(|v| v != "--target=x86_64-unknown-linux-musl");
    let status = Command::new("zig").args(["cc", "-target", "x86_64-linux-musl"])
        .args(args).status().expect("cannot run Zig");
    exit(status.code().unwrap_or(1));
}
'@
    if (!(Test-Path -LiteralPath "$wrapper.exe") -or
        !(Test-Path -LiteralPath "$wrapper.rs") -or
        ([IO.File]::ReadAllText("$wrapper.rs") -ne $source)) {
        [IO.File]::WriteAllText("$wrapper.rs", $source)
        rustc --edition=2021 "$wrapper.rs" -o "$wrapper.exe"
        if ($LASTEXITCODE) { throw 'Cannot build Zig compiler wrapper.' }
    }
    Set-GptBuildVariable 'CC_x86_64_unknown_linux_musl' "$wrapper.exe"
    Set-GptBuildVariable 'AR_x86_64_unknown_linux_musl' 'zig ar'
    Set-GptBuildVariable 'CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER' $linker
    $flags = @("--sysroot=$sysroot", '-Clinker-flavor=ld.lld', '-Clink-self-contained=yes', '-Ctarget-feature=+crt-static')
    Set-GptBuildVariable 'CARGO_ENCODED_RUSTFLAGS' ($flags -join [char]31)
    cargo build --release --locked --no-default-features --bin baili-server --target $target --target-dir $build
    if ($LASTEXITCODE) { throw 'Linux server build failed' }
    $exe = Join-Path $build "$target/release/baili-server"
    # Verify a static little-endian x86_64 ELF. Static PIE binaries can
    # contain relocation data but must have neither PT_INTERP nor DT_NEEDED.
    $elf = [IO.BinaryReader]::new([IO.File]::OpenRead($exe))
    try {
        if ($elf.ReadUInt32() -ne 0x464c457f -or $elf.ReadUInt16() -ne 0x0102) { throw 'Expected ELF64' }
        $elf.BaseStream.Position = 18
        if ($elf.ReadUInt16() -ne 62) { throw 'Expected x86_64' }
        $elf.BaseStream.Position = 32
        $offset = $elf.ReadInt64()
        $elf.BaseStream.Position = 54
        $entry = $elf.ReadUInt16()
        $count = $elf.ReadUInt16()
        for ($i = 0; $i -lt $count; $i++) {
            $elf.BaseStream.Position = $offset + $i * $entry
            $kind = $elf.ReadUInt32()
            if ($kind -eq 3) { throw 'Unexpected dynamic loader' }
            if ($kind -eq 2) {
                $elf.BaseStream.Position += 4
                $dynamic = $elf.ReadInt64()
                $elf.BaseStream.Position += 16
                $length = $elf.ReadInt64()
                for ($j = 0; $j -lt $length; $j += 16) {
                    $elf.BaseStream.Position = $dynamic + $j
                    $tag = $elf.ReadInt64()
                    if ($tag -eq 0) { break }
                    if ($tag -eq 1) { throw 'Unexpected shared library dependency' }
                }
            }
        }
    } finally { $elf.Dispose() }
    Copy-Item -LiteralPath $exe -Destination "$out/gpt-api-server" -Force
    Write-Host "Linux x86_64 musl -> $out/gpt-api-server"
    if (!$SkipPackage) { & "$PSScriptRoot/package-linux.ps1" }
} finally {
    foreach ($name in $old.Keys) { [Environment]::SetEnvironmentVariable($name, $old[$name], 'Process') }
    Pop-Location
}
