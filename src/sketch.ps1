$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Windows.Forms,System.Drawing
$f=New-Object Windows.Forms.Form
$f.Text='Codex Lite sketch';$f.ClientSize=New-Object Drawing.Size(640,450);$f.StartPosition='CenterScreen';$f.FormBorderStyle='FixedDialog';$f.MaximizeBox=$false
$bmp=New-Object Drawing.Bitmap(640,400);$g=[Drawing.Graphics]::FromImage($bmp);$g.Clear([Drawing.Color]::White);$g.SmoothingMode='AntiAlias'
if ($env:CODEX_LITE_CAPTURE -eq '1') {
    Add-Type 'using System;using System.Runtime.InteropServices;public static class LiteCapture{[StructLayout(LayoutKind.Sequential)]public struct Rect{public int L,T,R,B;}[DllImport("user32.dll")]public static extern bool GetWindowRect(IntPtr h,out Rect r);[DllImport("user32.dll")]public static extern bool PrintWindow(IntPtr h,IntPtr dc,uint flags);}'
    $select=New-Object Windows.Forms.Form;$select.Text='Choose a window';$select.ClientSize=New-Object Drawing.Size(475,305)
    $list=New-Object Windows.Forms.ListBox;$list.SetBounds(10,10,455,242)
    $windows=@(Get-Process | Where-Object { $_.MainWindowHandle -ne 0 -and $_.MainWindowTitle })
    foreach($window in $windows){$null=$list.Items.Add($window.MainWindowTitle)}
    $ok=New-Object Windows.Forms.Button;$ok.Text='Preview';$ok.SetBounds(365,263,100,32);$ok.DialogResult='OK'
    $select.Controls.AddRange(@($list,$ok));$select.StartPosition='CenterScreen'
    if($select.ShowDialog() -ne 'OK' -or $list.SelectedIndex -lt 0){exit}
    $target=$windows[$list.SelectedIndex].MainWindowHandle;$select.Dispose()
    $rect=New-Object LiteCapture+Rect
    if(![LiteCapture]::GetWindowRect($target,[ref]$rect)){throw 'Window unavailable'}
    $g.Dispose();$bmp.Dispose();$bmp=New-Object Drawing.Bitmap(($rect.R-$rect.L),($rect.B-$rect.T))
    $g=[Drawing.Graphics]::FromImage($bmp);$dc=$g.GetHdc()
    try{$captured=[LiteCapture]::PrintWindow($target,$dc,2)}finally{$g.ReleaseHdc($dc)}
    if(!$captured){throw 'Window capture unavailable'}
    $f.Text='Preview window attachment'
}
$pen=New-Object Drawing.Pen([Drawing.Color]::Black,3)
$c=New-Object Windows.Forms.PictureBox;$c.Size=$bmp.Size;$c.Image=$bmp
$c.Add_MouseDown({if($_.Button -eq 'Left'){$script:last=$_.Location;$g.FillEllipse([Drawing.Brushes]::Black,$_.X-1,$_.Y-1,3,3);$c.Invalidate();$c.Capture=$true}})
$c.Add_MouseMove({if($script:last -and $_.Button -eq 'Left'){$g.DrawLine($pen,$script:last,$_.Location);$script:last=$_.Location;$c.Invalidate()}})
$c.Add_MouseUp({$script:last=$null;$c.Capture=$false})
if($env:CODEX_LITE_CAPTURE -eq '1'){$c.Enabled=$false;$c.Size=New-Object Drawing.Size(640,400);$c.SizeMode='Zoom'}
$f.Controls.Add($c)
$b=New-Object Windows.Forms.Button;$b.Text=if($env:CODEX_LITE_CAPTURE -eq '1'){'Attach window'}else{'Attach sketch'};$b.SetBounds(510,412,118,29);$b.DialogResult='OK';$f.Controls.Add($b)
$b=New-Object Windows.Forms.Button;$b.Visible=$env:CODEX_LITE_CAPTURE -ne '1';$b.Text='Clear';$b.SetBounds(12,412,80,29);$b.Add_Click({$g.Clear([Drawing.Color]::White);$c.Invalidate()});$f.Controls.Add($b)
if ($f.ShowDialog() -eq 'OK'){$folder=Join-Path $env:CODEX_LITE_STORAGE 'sketches';$null=[IO.Directory]::CreateDirectory($folder);$file=Join-Path $folder (([guid]::NewGuid().ToString())+'.png');$bmp.Save($file,[Drawing.Imaging.ImageFormat]::Png);[Console]::OutputEncoding=New-Object Text.UTF8Encoding($false);[Console]::Write($file)}
$g.Dispose();$pen.Dispose();$f.Dispose();$bmp.Dispose()
