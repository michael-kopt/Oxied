# The start of two builds in turns, because separate runs in the virtual machine
# differ by half. run-vm.ps1 -Against <old ox.exe> -Names measure-against
param([Parameter(Mandatory)][string]$Exe, [string]$Root, [int]$Launches = 90)
. (Join-Path $PSScriptRoot 'guard.ps1')
if (-not $Root) { $Root = $TestWork }
Assert-TestPath $Root
. (Join-Path $PSScriptRoot 'common.ps1')
$new = $Exe; $old = "${TestRoot}against.exe"; [void][IO.Directory]::CreateDirectory($Root)
$log = "$Root\against.txt"; $env:OXIED_TIMINGS = $log; $times = @{ $old = @(); $new = @() }
try {
    foreach ($i in 0..$Launches) {
        # Each is first in every second turn; the very first starts do not count.
        foreach ($Exe in $(if ($i % 2) { $old, $new } else { $new, $old })) {
            Remove-Item $log -Force -ErrorAction SilentlyContinue; Launch @()
            if (-not (WaitFor { (Test-Path $log) -and (Get-Content $log) -match '^first_paint ' })) { throw 'no first_paint' }
            Start-Sleep -Milliseconds 100; if ((Quit) -ne 0) { throw 'it did not close cleanly' }
            if ($i) { $times[$Exe] += [double]([regex]::Match(((Get-Content $log) -match '^first_paint ')[0], 'ms=([\d.]+)').Groups[1].Value) }
        }
    }
    foreach ($one in @('old', $old), @('new', $new)) {
        $s = @($times[$one[1]] | Sort-Object)
        'Start to empty window, {0}  median {1,6:n1} ms   quarters {2,6:n1} to {3,6:n1} ms   ({4} each, in turns)' -f $one[0], $s[$s.Count / 2], $s[$s.Count / 4], $s[$s.Count * 3 / 4], $s.Count
    }
} finally { $env:OXIED_TIMINGS = $null; if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() }; Remove-Item $log, $old -Force -ErrorAction SilentlyContinue }
