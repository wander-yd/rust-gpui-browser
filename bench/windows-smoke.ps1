# Starts the built browser on a Windows machine with three tabs of visibility-probe.html and
# checks, from the test server's log, that the shown tab loaded and that the other two were
# told they are in the background. Used by .github/workflows/windows-build.yml.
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

Start-Sleep -Seconds 40
$stillRunning = -not $app.HasExited

# Best effort: a picture of the desktop, to see what the window really looks like.
try {
    Add-Type -AssemblyName System.Windows.Forms, System.Drawing
    $bounds = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bitmap = New-Object System.Drawing.Bitmap $bounds.Width, $bounds.Height
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $graphics.CopyFromScreen($bounds.Location, [System.Drawing.Point]::Empty, $bounds.Size)
    $bitmap.Save("$OutDir\screenshot.png")
} catch {
    Write-Host "No screenshot: $_"
}

if ($stillRunning) { Stop-Process -Id $app.Id -Force }
Get-Process rust-gpui-browser -ErrorAction SilentlyContinue | Stop-Process -Force
Stop-Process -Id $server.Id -Force
Remove-Item -Recurse -Force $env:BROWSER_PROFILE_DIR -ErrorAction SilentlyContinue

$log = Get-Content "$OutDir\server.log" -ErrorAction SilentlyContinue
# Only the last beats count: the first ones are sent while the tabs are still being set up.
function LastState($id) {
    $beats = @($log | Select-String "GET /beat\?id=$id&s=(\w+)&n=\d+&frames=(\d+)")
    if ($beats.Count -eq 0) { return $null }
    $match = $beats[-1].Matches[0]
    [pscustomobject]@{ State = $match.Groups[1].Value; Frames = [int]$match.Groups[2].Value; Beats = $beats.Count }
}
$a = LastState 'A'; $b = LastState 'B'; $c = LastState 'C'
Write-Host "browser still running after 40 s: $stillRunning"
Write-Host "tab A: $($a | Out-String)"; Write-Host "tab B: $($b | Out-String)"; Write-Host "tab C: $($c | Out-String)"
Write-Host '--- browser stdout'; Get-Content "$OutDir\app.out" -ErrorAction SilentlyContinue | Select-Object -Last 20
Write-Host '--- browser stderr'; Get-Content "$OutDir\app.err" -ErrorAction SilentlyContinue | Select-Object -Last 40

$failures = @()
if (-not $stillRunning) { $failures += 'the browser exited or crashed within 40 seconds' }
if (-not $a) { $failures += 'the first tab never ran its page (embedding or loading is broken)' }
elseif ($a.State -ne 'visible') { $failures += "the shown tab reports '$($a.State)', expected 'visible'" }
elseif ($a.Frames -lt 10) { $failures += "the shown tab painted only $($a.Frames) frames" }
foreach ($tab in @(@('B', $b), @('C', $c))) {
    if (-not $tab[1]) { $failures += "background tab $($tab[0]) never ran its page" }
    elseif ($tab[1].State -ne 'hidden') { $failures += "background tab $($tab[0]) reports '$($tab[1].State)', expected 'hidden'" }
}
if ($failures) {
    $failures | ForEach-Object { Write-Host "::error::Smoke test: $_" }
    exit 1
}
Write-Host 'Smoke test passed.'
