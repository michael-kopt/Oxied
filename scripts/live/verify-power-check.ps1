# M3: what is there after the loss of power that verify-power-arm.ps1 prepared.
# Not a suite of its own, see run-power.ps1.
param([Parameter(Mandatory)][string]$Exe, [string]$Root)
. (Join-Path $PSScriptRoot 'guard.ps1')
if (-not $Root) { $Root = $TestWork }
Assert-TestPath $Root
. (Join-Path $PSScriptRoot 'common.ps1')
$fx = Join-Path $Root 'power'
function Shown { WaitFor { (TabNames).Count -eq 1 -and "$(Status)" -notmatch '^(Opening|$)' } }
function Read-All([string]$path) { [IO.File]::ReadAllText($path) }
function At([long]$offset, [int]$count) { $f = [IO.File]::Open("$case\big.bin", 'Open', 'Read', 'ReadWrite, Delete'); $b = [byte[]]::new($count); $f.Position = $offset; [void]$f.Read($b); $f.Close(); [Text.Encoding]::ASCII.GetString($b) }
try {
    Get-ChildItem $TestRoot -Filter 'ox-*.exe' | Where-Object FullName -NE $Exe | ForEach-Object { Remove-Item $_.FullName -Force -ErrorAction SilentlyContinue }
    foreach ($stage in 'journal-half', 'checkpoint-written', 'save-writing', 'save-written', 'save-noted', 'save-replaced') {
        $case = "$fx\$stage"; $TestData = "$case\data"; $file = Read-All "$case\text.txt"
        Launch -Keep; [void](Shown); $all = Everything
        $want = if ($stage -match 'save') { 'newbase' } else { '1base' }
        # The new name may not have reached the disk; then the old file is there.
        $right = if ($stage -eq 'save-replaced') { $file -cin 'base', 'newbase' } else { $file -ceq 'base' }
        Check "power lost at $stage" ($right -and $all -ceq $want) "file '$file', tab '$all'"
        Check '  the tab knows whether it is saved' (WaitFor { ((Title) -match '^\*') -eq ($file -ceq 'base') }) "'$(Title)', file '$file'"
        Check '  no files are left' (@(Get-ChildItem $case -Filter *.ox-new -Force).Count -eq 0) "$((Get-ChildItem $case -Force).Name)"
        $p.Kill(); $p.WaitForExit()
    }
    foreach ($stage in 'patch-recorded', 'patch-writing', 'patch-written') {
        $case = "$fx\$stage"; $TestData = "$case\data"; $between = "$(At 1000 9),$(At 60000000 9)"
        Launch -Keep; $asked = Asked 1500; if ($asked) { Answer 'y' }; [void](Shown); $now = "$(At 1000 9),$(At 60000000 9)"
        $mixed = $between -cnotin 'old bytes,old bytes', 'NEW bytes,NEW bytes'
        Check "power lost at $stage" ($asked -eq $mixed -and $now -ceq $(if ($mixed) { 'NEW bytes,NEW bytes' } else { $between })) "asked=$asked before '$between' after '$now'"
        if ($stage -ne 'patch-writing') { Check '  no more and no less was written than is known' ($between -ceq $(if ($stage -eq 'patch-written') { 'NEW bytes,NEW bytes' } else { 'old bytes,old bytes' })) "'$between'" }
        GoTo '60000000'
        Check '  the tab has the changes' (WaitFor { (BytesAt 60000000 9) -ceq 'NEW bytes' -and ((Title) -match '^\*') -eq ($now -cmatch 'old') }) "'$(BytesAt 60000000 9)' '$(Title)'"
        $p.Kill(); $p.WaitForExit()
    }
    $case = "$fx\typing"; $TestData = "$case\data"; Launch -Keep; [void](Shown); $all = Everything
    $times = @((Read-All "$case\sent.txt").Trim([char]0, "`n") -split "`n" | Where-Object { $_ -match '^\d+$' } | ForEach-Object { [long]$_ })
    $sent = -join (0..($times.Count + 5) | ForEach-Object { [char](97 + $_ % 26) })
    $lost = if ($all.Length -lt $times.Count) { $times[-1] - $times[$all.Length] } else { 0 }
    Write-Host "INFO the loss of power cost the last $lost ms of typing, $($all.Length) of $($times.Count) letters are there"
    Check 'power lost while typing: at most two seconds are missing' ($all.Length -gt 0 -and $sent.StartsWith($all) -and $lost -le 2000) "$($all.Length) of $($times.Count), $lost ms"
} catch { Check 'the script ran to its end' $false "$_ at line $($_.InvocationInfo.ScriptLineNumber)" }
finally { if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() } }
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "$failures failure(s)"
exit $failures
