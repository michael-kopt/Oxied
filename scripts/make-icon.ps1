# Draws the program's icon, crates\oxied-windows\assets\ox.ico: a dark tile with
# a ring in the orange of rust and a white cross, read as "Ox" or as the "0x" of a hex number.
# Every size is drawn on its own, so the small ones stay simple and sharp.
# Usage: .\scripts\make-icon.ps1 [-Preview <file.png>]
param([string]$Preview)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$ico = Join-Path (Split-Path -Parent $PSScriptRoot) 'crates\oxied-windows\assets\ox.ico'

function Color([string]$hex) { [Drawing.ColorTranslator]::FromHtml($hex) }

function Draw([int]$size) {
    $scale = 4                                       # drawn larger, then reduced
    $big = [Drawing.Bitmap]::new($size * $scale, $size * $scale)
    $g = [Drawing.Graphics]::FromImage($big)
    $g.SmoothingMode = 'AntiAlias'; $g.PixelOffsetMode = 'HighQuality'
    $g.ScaleTransform($size * $scale / 256, $size * $scale / 256)
    $small = $size -le 24

    # The tile, with round corners.
    $edge = if ($small) { 2 } else { 8 }
    $round = 88; $far = 256 - $edge - $round
    $tile = [Drawing.Drawing2D.GraphicsPath]::new()
    $tile.AddArc($edge, $edge, $round, $round, 180, 90); $tile.AddArc($far, $edge, $round, $round, 270, 90)
    $tile.AddArc($far, $far, $round, $round, 0, 90); $tile.AddArc($edge, $far, $round, $round, 90, 90)
    $tile.CloseFigure()
    $g.FillPath([Drawing.SolidBrush]::new((Color '#2A2F31')), $tile)

    # The letters.
    $wide = if ($small) { 32 } else { 26 }
    $g.DrawEllipse([Drawing.Pen]::new((Color '#C8551B'), $wide), 38, 62, 84, 132)
    $pen = [Drawing.Pen]::new((Color '#FFFFFF'), $wide); $pen.StartCap = $pen.EndCap = 'Round'
    $g.DrawLine($pen, 156, 118, 214, 192); $g.DrawLine($pen, 214, 118, 156, 192)
    $g.Dispose()

    $bitmap = [Drawing.Bitmap]::new($size, $size)
    $g = [Drawing.Graphics]::FromImage($bitmap)
    $g.InterpolationMode = 'HighQualityBicubic'; $g.PixelOffsetMode = 'HighQuality'; $g.CompositingMode = 'SourceCopy'
    $wrap = [Drawing.Imaging.ImageAttributes]::new(); $wrap.SetWrapMode('TileFlipXY')
    $g.DrawImage($big, [Drawing.Rectangle]::new(0, 0, $size, $size), 0, 0, $big.Width, $big.Height, 'Pixel', $wrap)
    $g.Dispose(); $big.Dispose()
    $bitmap
}

# One image of the file: PNG for the largest, a bitmap with its mask for the rest.
function Encode($bitmap) {
    $size = $bitmap.Width
    $stream = [IO.MemoryStream]::new()
    if ($size -ge 256) { $bitmap.Save($stream, [Drawing.Imaging.ImageFormat]::Png); return , $stream.ToArray() }
    $w = [IO.BinaryWriter]::new($stream)
    $mask = [int][math]::Ceiling($size / 32) * 4 * $size
    $w.Write([int]40); $w.Write([int]$size); $w.Write([int]($size * 2)); $w.Write([int16]1); $w.Write([int16]32)
    $w.Write([int]0); $w.Write([int]($size * $size * 4 + $mask)); foreach ($i in 1..4) { $w.Write([int]0) }
    for ($y = $size - 1; $y -ge 0; $y--) { for ($x = 0; $x -lt $size; $x++) { $w.Write([int]$bitmap.GetPixel($x, $y).ToArgb()) } }
    $w.Write([byte[]]::new($mask))
    , $stream.ToArray()
}

$sizes = 16, 20, 24, 32, 40, 48, 64, 256
$bitmaps = foreach ($size in $sizes) { Draw $size }
$images = [Collections.Generic.List[byte[]]]::new(); foreach ($b in $bitmaps) { $images.Add((Encode $b)) }
$file = [IO.MemoryStream]::new(); $w = [IO.BinaryWriter]::new($file)
$w.Write([int16]0); $w.Write([int16]1); $w.Write([int16]$sizes.Count)
$offset = 6 + 16 * $sizes.Count
for ($i = 0; $i -lt $sizes.Count; $i++) {
    $w.Write([byte]($sizes[$i] % 256)); $w.Write([byte]($sizes[$i] % 256)); $w.Write([int16]0)
    $w.Write([int16]1); $w.Write([int16]32); $w.Write([int]$images[$i].Length); $w.Write([int]$offset)
    $offset += $images[$i].Length
}
foreach ($image in $images) { $w.Write($image) }
[IO.File]::WriteAllBytes($ico, $file.ToArray())
Write-Host "Wrote $ico ($($file.Length) bytes)"

if ($Preview) {
    # Real sizes on light and dark, and the small ones enlarged.
    $sheet = [Drawing.Bitmap]::new(1100, 620); $g = [Drawing.Graphics]::FromImage($sheet)
    $g.Clear((Color '#F3F3F3')); $g.FillRectangle([Drawing.SolidBrush]::new((Color '#1C1C1C')), 0, 310, 1100, 310)
    $g.InterpolationMode = 'NearestNeighbor'; $g.PixelOffsetMode = 'Half'
    foreach ($top in 0, 310) {
        $g.DrawImage($bitmaps[-1], 20, $top + 27, 256, 256)
        $x = 300; foreach ($b in $bitmaps[0..6]) { $g.DrawImage($b, $x, $top + 30, $b.Width, $b.Height); $x += $b.Width + 20 }
        $x = 300; foreach ($b in $bitmaps[0], $bitmaps[2], $bitmaps[3], $bitmaps[5]) { $g.DrawImage($b, $x, $top + 120, 160, 160); $x += 185 }
    }
    $g.Dispose(); $sheet.Save($Preview); $sheet.Dispose()
}
