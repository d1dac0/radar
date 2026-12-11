# Starts Radar against the sample server and saves a picture of its window.
# Usage: powershell -File dev\screenshot.ps1 -Query "sample" -Out docs\screenshot.png
param(
    [string]$Query = "",
    [string]$Out = "docs\screenshot.png",
    [int]$WaitSeconds = 5,
    [string]$BaseUrl = "http://127.0.0.1:47821",
    [switch]$KeepOpen
)

Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class RadarWin {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint flags);
}
"@
[RadarWin]::SetProcessDPIAware() | Out-Null

$root = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $root "target\debug\radar.exe"
$env:RADICLE_SEARCH_BASE_URL = $BaseUrl
# Opens the window without keyboard focus, so it does not take over typing.
# The window closes by itself once the picture is saved.
$env:RADAR_BACKGROUND = "1"
$arguments = @()
if ($Query) { $arguments = @($Query) }
if ($arguments.Count -gt 0) {
    $process = Start-Process -FilePath $exe -ArgumentList $arguments -PassThru
} else {
    $process = Start-Process -FilePath $exe -PassThru
}
Start-Sleep -Seconds $WaitSeconds
$process.Refresh()
$handle = $process.MainWindowHandle
if ($handle -eq [IntPtr]::Zero) { Write-Output "No window found"; exit 1 }

$rect = New-Object RadarWin+RECT
[RadarWin]::GetWindowRect($handle, [ref]$rect) | Out-Null
$width = $rect.Right - $rect.Left
$height = $rect.Bottom - $rect.Top
$bitmap = New-Object System.Drawing.Bitmap $width, $height
$graphics = [System.Drawing.Graphics]::FromImage($bitmap)
# PrintWindow draws only this window, so nothing else on screen is captured.
$hdc = $graphics.GetHdc()
[RadarWin]::PrintWindow($handle, $hdc, 2) | Out-Null
$graphics.ReleaseHdc($hdc)
$target = Join-Path $root $Out
New-Item -ItemType Directory -Force (Split-Path -Parent $target) | Out-Null
$bitmap.Save($target, [System.Drawing.Imaging.ImageFormat]::Png)
$graphics.Dispose(); $bitmap.Dispose()
Write-Output "Saved $target ($width x $height)"
if (-not $KeepOpen) { Stop-Process -Id $process.Id -Force }
