# Starts Radar against the sample server and saves a picture of its window.
# Usage: powershell -File dev\screenshot.ps1 -Query "sample" -Out docs\screenshot.png
#
# Exits with 1, and saves nothing, when the build is missing, no window
# appears, or the capture comes out blank. The Radar it started is stopped
# in every case, unless -KeepOpen is given and the capture worked.
param(
    [string]$Query = "",
    [string]$Out = "docs\screenshot.png",
    # How long to let the window load its results once it is on screen.
    [int]$WaitSeconds = 5,
    # How long to wait for the window to appear at all.
    [int]$TimeoutSeconds = 30,
    [string]$BaseUrl = "http://127.0.0.1:47821",
    [string]$Exe = "",
    [switch]$KeepOpen
)

$ErrorActionPreference = "Stop"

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
if (-not $Exe) { $Exe = Join-Path $root "target\debug\radar.exe" }
if (-not (Test-Path -LiteralPath $Exe -PathType Leaf)) {
    Write-Error "No Radar build at $Exe. Run 'cargo build' first." -ErrorAction Continue
    exit 1
}

# True when every sampled pixel has the same colour, as in a failed capture.
function Test-BlankPicture([System.Drawing.Bitmap]$picture) {
    $first = $picture.GetPixel(0, 0)
    for ($x = 0; $x -lt 24; $x++) {
        for ($y = 0; $y -lt 24; $y++) {
            $pixel = $picture.GetPixel(
                [int]($x * ($picture.Width - 1) / 23),
                [int]($y * ($picture.Height - 1) / 23))
            if ($pixel.ToArgb() -ne $first.ToArgb()) { return $false }
        }
    }
    return $true
}

$env:RADICLE_SEARCH_BASE_URL = $BaseUrl
# Opens the window without keyboard focus, so it does not take over typing.
$env:RADAR_BACKGROUND = "1"
$arguments = @()
if ($Query) { $arguments = @($Query) }

$process = $null
$saved = $false
try {
    # A debug build is a console program: -NoNewWindow keeps it in this
    # script's console, so no console window opens and takes the focus.
    if ($arguments.Count -gt 0) {
        $process = Start-Process -FilePath $Exe -ArgumentList $arguments -NoNewWindow -PassThru
    } else {
        $process = Start-Process -FilePath $Exe -NoNewWindow -PassThru
    }

    # Wait for Radar's own window, checking twice a second.
    $handle = [IntPtr]::Zero
    $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
    while ($handle -eq [IntPtr]::Zero -and (Get-Date) -lt $deadline) {
        if ($process.HasExited) { throw "Radar exited with code $($process.ExitCode) before showing a window." }
        Start-Sleep -Milliseconds 500
        $process.Refresh()
        if ($process.MainWindowTitle -eq "Radar") { $handle = $process.MainWindowHandle }
    }
    if ($handle -eq [IntPtr]::Zero) { throw "No Radar window appeared within $TimeoutSeconds seconds." }

    # Let the search answer and the window draw it.
    Start-Sleep -Seconds $WaitSeconds

    $rect = New-Object RadarWin+RECT
    if (-not [RadarWin]::GetWindowRect($handle, [ref]$rect)) { throw "Could not read the window's size." }
    $width = $rect.Right - $rect.Left
    $height = $rect.Bottom - $rect.Top
    if ($width -le 0 -or $height -le 0) { throw "The window has no size ($width x $height)." }

    $bitmap = New-Object System.Drawing.Bitmap $width, $height
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    try {
        # PrintWindow draws only this window, so nothing else on screen is captured.
        $hdc = $graphics.GetHdc()
        $printed = [RadarWin]::PrintWindow($handle, $hdc, 2)
        $graphics.ReleaseHdc($hdc)
        if (-not $printed) { throw "PrintWindow could not capture the window." }
        if (Test-BlankPicture $bitmap) { throw "The capture is blank; nothing was saved." }

        $target = Join-Path $root $Out
        New-Item -ItemType Directory -Force (Split-Path -Parent $target) | Out-Null
        $bitmap.Save($target, [System.Drawing.Imaging.ImageFormat]::Png)
        $saved = $true
        Write-Output "Saved $target ($width x $height)"
    } finally {
        $graphics.Dispose()
        $bitmap.Dispose()
    }
} catch {
    Write-Error $_ -ErrorAction Continue
} finally {
    # Only the Radar this script started, and only if it is still running.
    if ($process -and -not $process.HasExited -and -not ($KeepOpen -and $saved)) {
        Stop-Process -Id $process.Id -Force
    }
}
if (-not $saved) { exit 1 }
