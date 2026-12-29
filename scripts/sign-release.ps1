<#
.SYNOPSIS
Sign one staged Windows EXE or MSI using an existing Windows code signing identity.
.DESCRIPTION
The timestamp service must support RFC 3161 over HTTPS. Signing and certificate
revocation checks need network access. A failure stops the build. Never distribute
the staged file from a failed run. No certificate or key is imported or exported.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string]$Path,
    [Parameter(Mandatory)][ValidatePattern('\A[0-9a-fA-F]{40}\z')][string]$Thumbprint,
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string]$TimestampUrl
)
$ErrorActionPreference = 'Stop'
$file = Get-Item -LiteralPath $Path -Force
if ($file -isnot [IO.FileInfo] -or $file.Extension -notin '.exe','.msi' -or
    ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
    $file.FullName -notmatch '\A[A-Za-z]:\\[^:]+\z') {
    throw 'Select a local staged EXE or MSI file.'
}
if (![Uri]::IsWellFormedUriString($TimestampUrl,[UriKind]::Absolute)) {
    throw 'Invalid RFC 3161 timestamp URL.'
}
$tsa = [Uri]$TimestampUrl
if ($tsa.Scheme -ne 'https' -or !$tsa.Host -or $tsa.UserInfo -or $tsa.Fragment) {
    throw 'Specify an HTTPS timestamp URL without credentials or a fragment.'
}

# Match a single identity in the personal stores. Never choose a certificate
# automatically or use a password from the command line.
$matchesByStore = @(
    foreach ($scope in 'CurrentUser','LocalMachine') {
        Get-ChildItem -Path "Cert:\$scope\My" -CodeSigningCert |
            Where-Object { $_.Thumbprint -eq $Thumbprint -and $_.HasPrivateKey } |
            ForEach-Object { [pscustomobject]@{ Scope=$scope; Certificate=$_ } }
    }
)
if ($matchesByStore.Count -ne 1) {
    throw 'Expected exactly one matching code signing certificate with a private key in a personal store.'
}
$cert = $matchesByStore[0].Certificate
$now = Get-Date
if ($cert.NotBefore -gt $now -or $cert.NotAfter -le $now -or $cert.Subject -eq $cert.Issuer) {
    throw 'Signing certificate is self-issued or outside its validity period.'
}
$chain = [Security.Cryptography.X509Certificates.X509Chain]::new()
try {
    $policy = $chain.ChainPolicy
    $policy.RevocationMode = 'Online'
    $policy.RevocationFlag = 'ExcludeRoot'
    $policy.VerificationFlags = 'NoFlag'
    $null = $policy.ApplicationPolicy.Add([Security.Cryptography.Oid]::new('1.3.6.1.5.5.7.3.3'))
    if (!$chain.Build($cert)) {
        throw ('Code signing certificate chain verification failed: ' + ($chain.ChainStatus.Status -join ', '))
    }
} finally { $chain.Dispose() }

$sdk = Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Windows Kits\10\bin'
$tool = Get-ChildItem -LiteralPath $sdk -Directory |
    Where-Object { $_.Name -match '^\d+\.\d+\.\d+\.\d+$' } |
    Sort-Object { [version]$_.Name } -Descending |
    ForEach-Object { Join-Path $_.FullName 'x64\signtool.exe' } |
    Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } |
    Select-Object -First 1
if (!$tool) { throw 'Windows SDK x64 SignTool was not found.' }
$toolSignature = Get-AuthenticodeSignature -LiteralPath $tool
if ($toolSignature.Status -ne 'Valid' -or
    $toolSignature.SignerCertificate.Subject -notmatch '(^|,\s*)O=Microsoft Corporation(,|$)') {
    throw 'Windows SDK SignTool publisher verification failed.'
}
if ((Get-AuthenticodeSignature -LiteralPath $file.FullName).Status -ne 'NotSigned') {
    throw 'Expected a fresh unsigned build artifact.'
}

# /sha1 identifies the certificate by its Windows thumbprint. Both digests
# used to sign and timestamp the release are SHA-256.
$store = @('/s','My','/sha1',$cert.Thumbprint)
if ($matchesByStore[0].Scope -eq 'LocalMachine') { $store += '/sm' }
& $tool sign @store /fd SHA256 /tr $tsa.AbsoluteUri /td SHA256 $file.FullName
if ($LASTEXITCODE -ne 0) { throw "SignTool signing or timestamping failed ($LASTEXITCODE)." }
& $tool verify /pa /all /tw $file.FullName
if ($LASTEXITCODE -ne 0) { throw "SignTool verification failed ($LASTEXITCODE)." }
$signed = Get-AuthenticodeSignature -LiteralPath $file.FullName
if ($signed.Status -ne 'Valid' -or $signed.SignerCertificate.Thumbprint -ne $Thumbprint -or
    !$signed.TimeStamperCertificate) {
    throw 'Authenticode publisher or timestamp verification failed.'
}
Write-Host "Verified Authenticode signature and timestamp on $($file.Name)."
