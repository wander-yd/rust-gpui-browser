# Starts the built browser on a Windows machine with three tabs of visibility-probe.html,
# switches tabs with real mouse clicks, closes one with Ctrl+W, and checks from the test
# server's log that after each step only the shown tab's page runs as visible. Then closes
# the window and checks that every process exits. Used by .github/workflows/windows-build.yml.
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
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr window, IntPtr processId);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr window, System.Text.StringBuilder name, int max);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct GUITHREADINFO {
        public int cbSize; public int flags;
        public IntPtr hwndActive, hwndFocus, hwndCapture, hwndMenuOwner, hwndMoveSize, hwndCaret;
        public RECT rcCaret;
    }
    [DllImport("user32.dll")] public static extern bool GetGUIThreadInfo(uint thread, ref GUITHREADINFO info);
    // The window class of whichever window of the foreground application has the keyboard.
    public static string FocusedClass() {
        IntPtr foreground = GetForegroundWindow();
        var info = new GUITHREADINFO();
        info.cbSize = Marshal.SizeOf(typeof(GUITHREADINFO));
        if (!GetGUIThreadInfo(GetWindowThreadProcessId(foreground, IntPtr.Zero), ref info)) return "unknown";
        var name = new System.Text.StringBuilder(256);
        GetClassName(info.hwndFocus, name, name.Capacity);
        return info.hwndFocus == IntPtr.Zero ? "no window" : name.ToString();
    }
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

# Sends Ctrl+W to the browser window.
function CloseTab {
    $app.Refresh()
    [Win32]::SetForegroundWindow($app.MainWindowHandle) | Out-Null
    $foreground = [Win32]::GetForegroundWindow() -eq $app.MainWindowHandle
    Write-Host "before Ctrl+W: browser window in front: $foreground; keyboard is in a window of class: $([Win32]::FocusedClass())"
    [System.Windows.Forms.SendKeys]::SendWait('^w')
}

# Each step: what to do, how long to wait, which tab must then be the only visible one, and
# which tabs are closed by then. With three tabs each is about 215 pixels wide and the tab
# bar is 36 pixels high.
$steps = @(
    @{ Name = 'startup, first tab shown'; Do = { };              Wait = 25; Shown = 'A'; Closed = @() },
    @{ Name = 'second tab clicked';       Do = { Click 320 18 }; Wait = 10; Shown = 'B'; Closed = @() },
    @{ Name = 'first tab clicked again';  Do = { Click 100 18 }; Wait = 10; Shown = 'A'; Closed = @() },
    @{ Name = 'first tab closed, Ctrl+W'; Do = { CloseTab };     Wait = 10; Shown = 'B'; Closed = @('A') }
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

# Close the window the way a person does and see whether everything exits.
$exitedInTime = $false
$leftOver = 0
if ($stillRunning) {
    $app.CloseMainWindow() | Out-Null
    $exitedInTime = $app.WaitForExit(10000)
    Start-Sleep -Seconds 2
    $leftOver = @(Get-Process rust-gpui-browser -ErrorAction SilentlyContinue).Count
}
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
elseif (-not $exitedInTime) { $failures += 'the browser did not exit within 10 seconds of closing its window' }
elseif ($leftOver -gt 0) { $failures += "$leftOver browser processes were left over after closing the window" }
Write-Host "still running after all steps: $stillRunning; exited after closing the window: $exitedInTime; processes left over: $leftOver"
foreach ($step in $steps) {
    Write-Host "--- $($step.Name)"
    foreach ($tab in 'A', 'B', 'C') {
        if ($step.Closed -contains $tab) {
            $late = @($beats | Where-Object { $_.Tab -eq $tab -and $_.Time -gt $step.To.AddSeconds(-5) -and $_.Time -le $step.To })
            Write-Host "tab ${tab}: closed, $($late.Count) reports in the last 5 seconds"
            if ($late.Count -gt 0) { $failures += "$($step.Name): tab $tab's page is still running" }
            continue
        }
        # The last two reports of the step: the earlier ones were sent while it settled.
        # The log's times are whole seconds, so the step's last second is left out: a
        # report from the start of the next step could fall into it.
        $seen = @($beats | Where-Object { $_.Tab -eq $tab -and $_.Time -gt $step.From -and $_.Time -lt $step.To.AddSeconds(-1) } |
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
