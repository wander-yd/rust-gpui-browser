# Starts the built browser on a Windows machine with three tabs of visibility-probe.html,
# switches tabs with real mouse clicks, and checks from the test server's log that after
# each step only the shown tab's page runs as visible. Used by
# .github/workflows/windows-build.yml.
#
# usage: pwsh bench/windows-smoke.ps1 <folder with rust-gpui-browser.exe> <folder for logs>
param(
    [Parameter(Mandatory)] [string] $AppDir,
    [Parameter(Mandatory)] [string] $OutDir
)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $OutDir | Out-Null
$OutDir = (Resolve-Path $OutDir).Path
$port = 8765
$page = "http://127.0.0.1:$port/visibility-probe.html"

$server = Start-Process python -PassThru -WindowStyle Hidden `
    -ArgumentList '-u', '-m', 'http.server', $port, '--bind', '127.0.0.1', '--directory', $PSScriptRoot `
    -RedirectStandardOutput "$OutDir\server.out" -RedirectStandardError "$OutDir\server.log"

$env:BROWSER_PROFILE_DIR = Join-Path $OutDir 'profile'
$app = Start-Process (Join-Path $AppDir 'rust-gpui-browser.exe') -PassThru `
    -ArgumentList "--url=$page#A", "--url=$page#B", "--url=$page#C", '--report-ready' `
    -RedirectStandardOutput "$OutDir\app.out" -RedirectStandardError "$OutDir\app.err"

Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class Win32 {
    [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X; public int Y; }
    [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr window, ref POINT point);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint dx, uint dy, uint data, UIntPtr extra);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
}
"@

# Best effort: a picture of the desktop, to see what the window really looks like.
function Screenshot($name) {
    try {
        $bounds = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
        $bitmap = New-Object System.Drawing.Bitmap $bounds.Width, $bounds.Height
        $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
        $graphics.CopyFromScreen($bounds.Location, [System.Drawing.Point]::Empty, $bounds.Size)
        $bitmap.Save("$OutDir\$name.png")
    } catch {
        Write-Host "No screenshot: $_"
    }
}

# Clicks at a position given relative to the top-left corner of the browser window's content.
function Click($x, $y) {
    $app.Refresh()
    $point = New-Object Win32+POINT
    $point.X = $x; $point.Y = $y
    [Win32]::SetForegroundWindow($app.MainWindowHandle) | Out-Null
    [Win32]::ClientToScreen($app.MainWindowHandle, [ref] $point) | Out-Null
    [Win32]::SetCursorPos($point.X, $point.Y) | Out-Null
    Start-Sleep -Milliseconds 200
    [Win32]::mouse_event(0x2, 0, 0, 0, [UIntPtr]::Zero)  # left button down
    [Win32]::mouse_event(0x4, 0, 0, 0, [UIntPtr]::Zero)  # left button up
}

# Each step: what to do, how long to wait, and which tab must then be the only visible one.
# With three tabs each is about 215 pixels wide and the tab bar is 36 pixels high.
$steps = @(
    @{ Name = 'startup, first tab shown';  Do = { };            Wait = 25; Shown = 'A' },
    @{ Name = 'second tab clicked';        Do = { Click 320 18 }; Wait = 10; Shown = 'B' },
    @{ Name = 'first tab clicked again';   Do = { Click 100 18 }; Wait = 10; Shown = 'A' }
)
$index = 0
foreach ($step in $steps) {
    $step.From = Get-Date
    & $step.Do
    Start-Sleep -Seconds $step.Wait
    $step.To = Get-Date
    $index++
    Screenshot "screenshot-$index"
}

$app.Refresh()
$stillRunning = -not $app.HasExited
if ($stillRunning) { Stop-Process -Id $app.Id -Force }
Get-Process rust-gpui-browser -ErrorAction SilentlyContinue | Stop-Process -Force
Stop-Process -Id $server.Id -Force
Remove-Item -Recurse -Force $env:BROWSER_PROFILE_DIR -ErrorAction SilentlyContinue

# One line per report a page sent: when, which tab, what it believes, frames painted so far.
$beats = @(Get-Content "$OutDir\server.log" -ErrorAction SilentlyContinue |
    Select-String '\[(.+?)\] "GET /beat\?id=(\w)&s=(\w+)&n=\d+&frames=(\d+)' |
    ForEach-Object {
        $g = $_.Matches[0].Groups
        [pscustomobject]@{
            Time   = [datetime]::ParseExact($g[1].Value, 'dd/MMM/yyyy HH:mm:ss', [cultureinfo]::InvariantCulture)
            Tab    = $g[2].Value
            State  = $g[3].Value
            Frames = [int] $g[4].Value
        }
    })

$failures = @()
if (-not $stillRunning) { $failures += 'the browser exited or crashed during the test' }
foreach ($step in $steps) {
    Write-Host "--- $($step.Name)"
    foreach ($tab in 'A', 'B', 'C') {
        # The last two reports of the step: the earlier ones were sent while it settled.
        $seen = @($beats | Where-Object { $_.Tab -eq $tab -and $_.Time -gt $step.From -and $_.Time -le $step.To } |
            Select-Object -Last 2)
        if ($seen.Count -lt 2) {
            Write-Host "tab ${tab}: no reports"
            $failures += "$($step.Name): tab $tab's page is not running"
            continue
        }
        $painting = $seen[1].Frames - $seen[0].Frames
        Write-Host "tab ${tab}: $($seen[1].State), $painting frames in the last 2 seconds"
        $expected = if ($tab -eq $step.Shown) { 'visible' } else { 'hidden' }
        if ($seen[1].State -ne $expected) {
            $failures += "$($step.Name): tab $tab reports '$($seen[1].State)', expected '$expected'"
        } elseif ($expected -eq 'visible' -and $painting -lt 10) {
            $failures += "$($step.Name): the shown tab $tab painted only $painting frames in 2 seconds"
        }
    }
}
Write-Host '--- browser stdout'; Get-Content "$OutDir\app.out" -ErrorAction SilentlyContinue | Select-Object -Last 20
Write-Host '--- browser stderr'; Get-Content "$OutDir\app.err" -ErrorAction SilentlyContinue | Select-Object -Last 40

if ($failures) {
    $failures | ForEach-Object { Write-Host "::error::Smoke test: $_" }
    exit 1
}
Write-Host 'Smoke test passed.'
