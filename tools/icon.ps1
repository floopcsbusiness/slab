# Draws crates/slab/assets/slab.ico: a slab with a hard red shadow.
Add-Type -AssemblyName System.Drawing
$root = Split-Path $PSScriptRoot
$frames = foreach ($n in 16, 20, 24, 32, 48, 64, 256) {
    $b = New-Object Drawing.Bitmap $n, $n
    $g = [Drawing.Graphics]::FromImage($b)
    $line = [Math]::Max(1, [Math]::Round($n / 14)); $off = [Math]::Max(2, [Math]::Round($n / 8)); $box = $n - $off
    $fill = { param($c, $x, $y, $w, $h) $g.FillRectangle((New-Object Drawing.SolidBrush ([Drawing.ColorTranslator]::FromHtml($c))), $x, $y, $w, $h) }
    & $fill '#E5383B' $off $off $box $box
    & $fill '#F1EEE8' 0 0 $box $box
    & $fill '#161616' $line $line ($box - 2 * $line) ($box - 2 * $line)
    $pad = 2 * $line + [Math]::Floor($n / 24); $bar = [Math]::Max(3, [Math]::Round($box * 0.3))
    & $fill '#F1EEE8' $pad ($box - $pad - $bar) ($box - 2 * $pad) $bar
    $m = New-Object IO.MemoryStream; $b.Save($m, [Drawing.Imaging.ImageFormat]::Png); if ($args[0]) { $b.Save("$($args[0])\icon$n.png") }
    , @($n, $m.ToArray())
}
$w = New-Object IO.BinaryWriter ([IO.File]::Create("$root\crates\slab\assets\slab.ico"))
$w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]$frames.Count); $at = 6 + 16 * $frames.Count
foreach ($f in $frames) {
    $s = [byte]($f[0] % 256); $w.Write($s); $w.Write($s); $w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]32); $w.Write([uint32]$f[1].Length); $w.Write([uint32]$at); $at += $f[1].Length
}
foreach ($f in $frames) { $w.Write([byte[]]$f[1]) }
$w.Close()
