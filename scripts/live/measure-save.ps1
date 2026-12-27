# How long saving takes, and what keeping changes costs while somebody types, for
# section 5 of the plan. Run with a release build, on a real PC:
#   pwsh -STA -File scripts\live\measure-save.ps1 [-Exe <path>] [-Size 1GB]
# It needs twice the size on the disk.
param([string]$Exe, [string]$Root, [long]$Size = 1GB, [int]$Saves = 5)
. (Join-Path $PSScriptRoot 'guard.ps1')
if (-not $Root) { $Root = $TestWork }
Assert-TestPath $Root
. (Join-Path $PSScriptRoot 'common.ps1')
if (-not $Exe) { $Exe = Join-Path $PSScriptRoot '..\..\dist\dev\ox.exe' }
$Exe = (Resolve-Path $Exe).Path
$fx = "$Root\measure-save"; [void][IO.Directory]::CreateDirectory($fx)
$small = "$fx\small.txt"; $big = "$fx\big.bin"; $log = "$fx\timings.txt"
[IO.File]::WriteAllText($small, "line of text`r`n" * 150)
$block = [byte[]]::new(16MB); [Random]::new(1).NextBytes($block); $f = [IO.File]::Create($big); for ($at = 0; $at -lt $Size; $at += $block.Length) { $f.Write($block) }; $f.Close()
function Lines([string]$event) { @(Get-Content $log) -match "^$event " }
function Row([string]$what, [double[]]$all) { $s = @($all | Sort-Object); '{0,-38} median {1,8:n1} ms   worst {2,8:n1} ms   ({3})' -f $what, $s[[int][math]::Floor(($s.Count - 1) / 2)], $s[-1], $s.Count }
function Get-Ms($lines) { $lines | ForEach-Object { [double][regex]::Match($_, ' ms=([\d.]+)').Groups[1].Value } }
function Measure-Saves([string]$path, [string]$what) {
    Remove-Item $log -Force -ErrorAction SilentlyContinue; $env:OXIED_TIMINGS = $log; Launch $path; $env:OXIED_TIMINGS = $null
    [void](WaitOpened (Split-Path $path -Leaf)); if ($path -eq $big) { Chord @() 0x2D }
    foreach ($i in 1..$Saves) { Keys '41'; [void](WaitFor { (Title) -match '^\*' }); Chord 0x11 0x53; if (-not (WaitFor { (Lines 'saved').Count -eq $i } 60000)) { throw 'not saved' } }
    Row $what (Get-Ms (Lines 'saved'))
}
try {
    Measure-Saves $small 'Save, 2 KB'
    foreach ($i in 1..100) { [void][W]::PostMessage($textView, 0x102, 97, 0); Start-Sleep -Milliseconds 100 }
    Start-Sleep 2; Row 'Write changes for a crash' (Get-Ms (Lines 'journal'))
    $code = Quit; Measure-Saves $big "Save, $($Size / 1GB) GB"
    [void](Quit)
} finally {
    $env:OXIED_TIMINGS = $null; if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() }
    Remove-Item $fx, $TestData -Recurse -Force -ErrorAction SilentlyContinue
}
