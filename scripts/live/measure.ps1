# The baselines of section 5 of the plan. Run with a release build, on a real
# PC and not in a virtual machine:
#   pwsh -STA -File scripts\live\measure.ps1 [-Exe <path>] [-Launches 20]
# Times end when the window has painted; what the display adds is not in them.
param([string]$Exe, [string]$Root, [int]$Launches = 20)
. (Join-Path $PSScriptRoot 'guard.ps1')
if (-not $Root) { $Root = $TestWork }
Assert-TestPath $Root
. (Join-Path $PSScriptRoot 'common.ps1')
if (-not $Exe) { $Exe = Join-Path $PSScriptRoot '..\..\dist\dev\ox.exe' }
$Exe = (Resolve-Path $Exe).Path
[void][IO.Directory]::CreateDirectory($Root)
$small = "$Root\measure.txt"; [IO.File]::WriteAllText($small, "line of text`r`n" * 150)
$log = "$Root\measure-timings.txt"; $env:OXIED_TIMINGS = $log
function Row([string]$what, [double[]]$all, [string]$unit) {
    $s = @($all | Sort-Object); $at = { param($q) $s[[math]::Min($s.Count - 1, [int][math]::Ceiling($q * $s.Count) - 1)] }
    '{0,-34} median {1,7:n1} {4}   95 % {2,7:n1} {4}   worst {3,7:n1} {4}' -f $what, (& $at .5), (& $at .95), $s[-1], $unit
}
# Starts it, waits for the event and for memory to settle, and closes it.
function Sample([string[]]$paths, [string]$event) {
    Remove-Item $log -Force -ErrorAction SilentlyContinue
    Launch $paths
    if (-not (WaitFor { (Test-Path $log) -and (Get-Content $log) -match "^$event " } 10000)) { throw "no $event" }
    Start-Sleep -Milliseconds 700; $p.Refresh()
    $private = $p.PrivateMemorySize64 / 1MB; $working = $p.WorkingSet64 / 1MB
    if ((Quit) -ne 0) { throw 'it did not close cleanly' }
    $line = @(Get-Content $log) -match "^$event " | Select-Object -First 1
    [pscustomobject]@{ Ms = [double]([regex]::Match($line, 'ms=([\d.]+)').Groups[1].Value); Private = $private; Working = $working }
}
try {
    [void](Sample @() 'first_paint')   # the first start reads the program from disk
    $empty = 1..$Launches | ForEach-Object { Sample @() 'first_paint' }
    $file = 1..$Launches | ForEach-Object { Sample @($small) 'content_since_launch' }
    "$($Launches) launches each, $(Get-Date -Format 'yyyy-MM-dd'), $((Get-CimInstance Win32_Processor).Name), Windows $([Environment]::OSVersion.Version)"
    Row 'Start to empty window' $empty.Ms 'ms'
    Row 'Start to the bytes of a small file' $file.Ms 'ms'
    Row 'Private memory, empty' $empty.Private 'MB'
    Row 'Private memory, small file' $file.Private 'MB'
    Row 'Working set, small file' $file.Working 'MB'
} finally {
    $env:OXIED_TIMINGS = $null
    if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() }
    Remove-Item $small, $log -Force -ErrorAction SilentlyContinue
}
