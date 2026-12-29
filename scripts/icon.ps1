# Encode the supplied transparent artwork as native ICO resolutions and web PNGs.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$base = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
function Get-GptPng ([string]$Name, [int]$Size) {
    $src = [Drawing.Image]::FromFile((Join-Path $base "assets/miku/$Name.png"))
    $dst = [Drawing.Bitmap]::new($Size, $Size, [Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $stream = [IO.MemoryStream]::new()
    $g = [Drawing.Graphics]::FromImage($dst)
    try {
        $g.CompositingMode = [Drawing.Drawing2D.CompositingMode]::SourceCopy
        $g.CompositingQuality = [Drawing.Drawing2D.CompositingQuality]::HighQuality
        $g.InterpolationMode = [Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
        $g.PixelOffsetMode = [Drawing.Drawing2D.PixelOffsetMode]::HighQuality
        $g.DrawImage($src,0,0,$Size,$Size)
        $dst.Save($stream,[Drawing.Imaging.ImageFormat]::Png)
        return ,$stream.ToArray()
    } finally {
        $g.Dispose()
        $stream.Dispose()
        $dst.Dispose()
        $src.Dispose()
    }
}
$stream = [IO.MemoryStream]::new()
$writer = [IO.BinaryWriter]::new($stream)
$sizes = 16,20,24,32,40,48,64,96,128,256
$writer.Write([uint16]0)
$writer.Write([uint16]1)
$writer.Write([uint16]$sizes.Length)
$offset = 6 + 16 * $sizes.Length
$icons = @{}
foreach ($size in $sizes) {
    $data = Get-GptPng 'icon' $size
    $icons[$size] = $data
    $length = [byte]($size % 256)
    $writer.Write([byte[]]($length,$length,0,0,1,0,32,0))
    $writer.Write([int]$data.Length)
    $writer.Write([int]$offset)
    $offset += $data.Length
}
foreach ($size in $sizes) { $writer.Write([byte[]]$icons[$size]) }
[IO.File]::WriteAllBytes((Join-Path $base 'server/icon.ico'),$stream.ToArray())
$writer.Dispose()
[IO.File]::WriteAllBytes((Join-Path $base 'client/public/miku-icon.png'),$icons[128])
[IO.File]::WriteAllBytes((Join-Path $base 'client/public/miku-welcome.png'),(Get-GptPng 'welcome' 832))
[IO.File]::WriteAllBytes((Join-Path $base 'client/public/miku-chat.png'),(Get-GptPng 'chat' 384))
