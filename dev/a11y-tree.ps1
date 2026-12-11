# Starts Radar against the sample server, without keyboard focus, and writes
# what a screen reader sees: the window's UI Automation tree, the same tree
# NVDA and Narrator read on Windows.
# Usage: powershell -File dev\a11y-tree.ps1 -Query "sample" -Out target\a11y.txt
#        powershell -File dev\a11y-tree.ps1 -Keys "Down,Down"
#
# -Keys sends Down, Up or Tab to Radar's window only, as window messages; the
# real keyboard is never used. Start the sample server first
# (python dev\mock_search.py). The Radar it started is stopped in every case.
param(
    [string]$Query = "sample",
    [string]$Out = "target\a11y.txt",
    [string]$Keys = "",
    [string]$BaseUrl = "http://127.0.0.1:47821",
    [string]$Exe = ""
)

$ErrorActionPreference = "Stop"

Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class RadarKeys {
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
}
"@

$root = Split-Path -Parent $PSScriptRoot
if (-not $Exe) { $Exe = Join-Path $root "target\debug\radar.exe" }
if (-not (Test-Path $Exe)) { throw "Build Radar first: cargo build" }
if ([System.IO.Path]::IsPathRooted($Out)) { throw "-Out is a path inside the repository, such as target\a11y.txt" }

$env:RADICLE_SEARCH_BASE_URL = $BaseUrl
# Opens the window without keyboard focus, so it does not take over typing.
$env:RADAR_BACKGROUND = "1"
$env:RADAR_UPDATE_CHECK = "off"

$process = Start-Process -FilePath $Exe -ArgumentList @($Query) -NoNewWindow -PassThru
try {
    $handle = [IntPtr]::Zero
    $deadline = (Get-Date).AddSeconds(30)
    while ($handle -eq [IntPtr]::Zero -and (Get-Date) -lt $deadline) {
        if ($process.HasExited) { throw "Radar exited with code $($process.ExitCode) before showing a window." }
        Start-Sleep -Milliseconds 500
        $process.Refresh()
        if ($process.MainWindowTitle -eq "Radar") { $handle = $process.MainWindowHandle }
    }
    if ($handle -eq [IntPtr]::Zero) { throw "No Radar window appeared within 30 seconds." }
    Start-Sleep -Seconds 4

    $codes = @{ Down = 0x28; Up = 0x26; Tab = 0x09 }
    foreach ($key in $Keys.Split(",", [System.StringSplitOptions]::RemoveEmptyEntries)) {
        $code = $codes[$key.Trim()]
        if (-not $code) { throw "Unknown key ${key}: use Down, Up or Tab." }
        [RadarKeys]::PostMessage($handle, 0x0100, [IntPtr]$code, [IntPtr]1) | Out-Null
        Start-Sleep -Milliseconds 60
        [RadarKeys]::PostMessage($handle, 0x0101, [IntPtr]$code, [IntPtr]([Int64]0xC0000001 -band 0xFFFFFFFF)) | Out-Null
        Start-Sleep -Milliseconds 400
    }

    $window = [System.Windows.Automation.AutomationElement]::FromHandle($handle)
    # The first request switches the accessibility tree on; let it build.
    $null = $window.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
    Start-Sleep -Seconds 1

    $walker = [System.Windows.Automation.TreeWalker]::ControlViewWalker
    $lines = New-Object System.Collections.Generic.List[string]
    function Write-Node($element, [int]$depth) {
        $info = $element.Current
        $type = $info.ControlType.ProgrammaticName -replace '^ControlType\.', ''
        $flags = @()
        if ($info.IsKeyboardFocusable) { $flags += "focusable" }
        $pattern = $null
        if ($element.TryGetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern, [ref]$pattern)) {
            if ($pattern.Current.IsSelected) { $flags += "selected" }
        }
        if ($element.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref]$pattern)) {
            $flags += "toggle " + $pattern.Current.ToggleState
        }
        if ($element.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref]$pattern)) {
            if ($type -eq "Edit") { $flags += "value '" + $pattern.Current.Value + "'" }
        }
        if ($info.HelpText) { $flags += "description '" + $info.HelpText + "'" }
        $line = ("  " * $depth) + "$type '$($info.Name)'"
        if ($flags) { $line += " [" + ($flags -join ", ") + "]" }
        $lines.Add($line)
        $child = $walker.GetFirstChild($element)
        while ($child -ne $null) { Write-Node $child ($depth + 1); $child = $walker.GetNextSibling($child) }
    }
    Write-Node $window 0

    $target = Join-Path $root $Out
    New-Item -ItemType Directory -Force (Split-Path -Parent $target) | Out-Null
    [System.IO.File]::WriteAllLines($target, $lines, (New-Object System.Text.UTF8Encoding $false))
    Write-Output "Saved $target ($($lines.Count) elements)"
} finally {
    # Only the Radar this script started.
    if (-not $process.HasExited) { Stop-Process -Id $process.Id -Force }
}
