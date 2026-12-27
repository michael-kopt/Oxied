# M3: the program ends at every point where that could do harm.
param([Parameter(Mandatory)][string]$Exe, [string]$Root)
. (Join-Path $PSScriptRoot 'guard.ps1')
if (-not $Root) { $Root = $TestWork }
Assert-TestPath $Root
. (Join-Path $PSScriptRoot 'common.ps1')
$fx = Join-Path $Root 'crash-fixture'
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue; [void][IO.Directory]::CreateDirectory($fx)
$text = "$fx\text.txt"; $big = "$fx\big.bin"
function Read-All([string]$path) { [IO.File]::ReadAllText($path) }
function Ended([string]$stage) { if (-not $p.WaitForExit(8000)) { throw "it did not end at $stage" } }
function Shown { WaitFor { (Status)[1] -ne '' -and (TabNames).Count -eq 1 -and "$(Status)" -notmatch 'Opening' }; }
function At([long]$offset, [int]$count) { $f = [IO.File]::Open($big, 'Open', 'Read', 'ReadWrite, Delete'); $b = [byte[]]::new($count); $f.Position = $offset; [void]$f.Read($b); $f.Close(); [Text.Encoding]::ASCII.GetString($b) }
try {
    # First a change that is safe, then another one that is cut off.
    foreach ($stage in 'session', 'checkpoint', 'checkpoint-written', 'journal-before', 'journal-half', 'journal-after') {
        [IO.File]::WriteAllText($text, 'base'); Launch $text -Stage $(if ($stage -eq 'session') { '' } else { $stage }); [void](WaitOpened 'text.txt')
        if ($stage -eq 'session') { $code = Quit; Launch $text -Keep -Stage 'session'; }
        if ($stage -match 'journal') { Keys '1'; Start-Sleep 2; Keys '2' } elseif ($stage -match 'check') { Keys '1' }
        Ended $stage; Launch -Keep; [void](Shown); $all = Everything
        $want = @{ session = 'base'; checkpoint = 'base'; 'checkpoint-written' = '1base'; 'journal-before' = '1base'; 'journal-half' = '1base'; 'journal-after' = '12base' }[$stage]
        Check "ended at $stage" ($all -ceq $want -and (Read-All $text) -ceq 'base') "'$all', wanted '$want'"
        if ($stage -eq 'journal-half') { Check 'an incomplete end is told' ((Status)[2] -match 'last changes may be missing') "'$((Status)[2])'" }
        Chord 0x11 0x57; if (Asked 800) { Answer 'n' }; $code = Quit
    }
    foreach ($stage in 'save-writing', 'save-written', 'save-noted', 'save-replaced') {
        [IO.File]::WriteAllText($text, 'base'); Launch $text -Stage $stage; [void](WaitOpened 'text.txt'); Keys 'new'; Chord 0x11 0x53
        Ended $stage; $now = Read-All $text; Launch -Keep; [void](Shown); $all = Everything
        $done = $stage -eq 'save-replaced'
        Check "ended at $stage" ($now -ceq $(if ($done) { 'newbase' } else { 'base' }) -and $all -ceq 'newbase') "file '$now', tab '$all'"
        Check '  the tab knows whether it is saved' (WaitFor { ((Title) -match '^\*') -ne $done }) "'$(Title)'"
        Check '  no files are left' (@(Get-ChildItem $fx -Filter *.ox-new -Force).Count -eq 0) "$((Get-ChildItem $fx -Force).Name)"
        Chord 0x11 0x57; if (Asked 800) { Answer 'n' }; $code = Quit
    }
    foreach ($case in @('patch-recorded', ''), @('patch-writing', 'y'), @('patch-writing', 'n'), @('patch-written', ''), @('patch-done', '')) {
        $stage, $answer = $case
        $f = [IO.File]::Create($big); $f.SetLength(70MB); foreach ($at in 1000, 60000000) { $f.Position = $at; $f.Write([Text.Encoding]::ASCII.GetBytes('old bytes')) }; $f.Close()
        Launch $big -Stage $stage; [void](WaitOpened 'big.bin'); foreach ($at in 1000, 60000000) { GoTo "$at"; Keys '4E4557' }
        [void](WaitFor { (BytesAt 60000000 3) -eq 'NEW' }); Choose 164; Answer 'y'; Ended $stage
        $between = "$(At 1000 9),$(At 60000000 9)"; Launch -Keep
        if ($answer) { Check "a file half written at $stage is asked about" ((Asked) -and (Question) -match 'Some are in the file') "'$between'"; (Picture 'crash-patch').Dispose(); Answer $answer }
        [void](Shown); $new = $answer -eq 'y' -or $stage -in 'patch-written', 'patch-done'
        $want = if ($new) { 'NEW bytes,NEW bytes' } else { 'old bytes,old bytes' }; $now = "$(At 1000 9),$(At 60000000 9)"
        Check "ended at $stage$(if ($answer) { ", answer $answer" })" ($now -ceq $want) "'$now', before '$between'"
        GoTo '60000000'
        Check '  the tab has the changes' (WaitFor { (BytesAt 60000000 9) -ceq 'NEW bytes' -and ((Title) -match '^\*') -ne $new }) "'$(BytesAt 60000000 9)' '$(Title)' '$((Status) -join '|')'"
        Check '  the record is gone' (WaitFor { @(Get-ChildItem "$TestData\Oxied\session" -Filter *.patch).Count -eq 0 }) 'still there'
        Chord 0x11 0x57; if (Asked 800) { Answer 'n' }; $code = Quit
    }
} catch { Check 'the script ran to its end' $false "$_ at line $($_.InvocationInfo.ScriptLineNumber)" }
finally { if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() }; if ($lock) { $lock.Close() } }
Remove-Item $fx, $TestData -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "$failures failure(s)"
exit $failures
