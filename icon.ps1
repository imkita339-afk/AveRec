Add-Type -AssemblyName System.Drawing
$b=[Drawing.Bitmap]::new(256,256)
$g=[Drawing.Graphics]::FromImage($b)
$g.SmoothingMode='AntiAlias'
$p=[Drawing.Drawing2D.GraphicsPath]::new()
$p.AddArc(0,0,144,144,180,90)
$p.AddArc(111,0,144,144,270,90)
$p.AddArc(111,111,144,144,0,90)
$p.AddArc(0,111,144,144,90,90)
$p.CloseFigure()
$g.FillPath([Drawing.SolidBrush]::new([Drawing.Color]::FromArgb(100,77,222)),$p)
$i=0
foreach($h in 24,54,84,42,21){
$pen=[Drawing.Pen]::new([Drawing.Color]::White,19)
if($i -eq 3){$pen.Color=[Drawing.Color]::FromArgb(89,227,191)}
$pen.StartCap=$pen.EndCap='Round'
$x=56+36*$i
$g.DrawLine($pen,$x,(128-$h),$x,(128+$h))
$i++
}
$b.Save("$PWD\icon.png",[Drawing.Imaging.ImageFormat]::Png)
$bytes=[IO.File]::ReadAllBytes("$PWD\icon.png")
[IO.File]::WriteAllBytes("$PWD\icon.ico",[byte[]](@(0,0,1,0,1,0,0,0,0,0,1,0,32,0)+[BitConverter]::GetBytes($bytes.Length)+@(22,0,0,0)+$bytes))
