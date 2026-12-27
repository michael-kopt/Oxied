# M3: files that other programs change or delete while Oxied is not running.
param([Parameter(Mandatory)][string]$Exe, [string]$Root)
. (Join-Path $PSScriptRoot 'guard.ps1')
if (-not $Root) { $Root = $TestWork }
Assert-TestPath $Root
. (Join-Path $PSScriptRoot 'common.ps1')
$fx = Join-Path $Root 'external-fixture'
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue; [void][IO.Directory]::CreateDirectory($fx)
$text = "$fx\text.txt"; $store = "$TestData\Oxied\session"
function Read-All { [IO.File]::ReadAllText($text) }
function Edited { [IO.File]::WriteAllText($text, 'old'); Launch $text; [void](WaitOpened 'text.txt'); Keys 'x'; [void](WaitFor { (Title) -match '^\*' }); if ((Quit) -ne 0) { throw 'it did not close' } }
function Shown { WaitFor { (TabNames).Count -eq 1 -and "$(Status)" -notmatch '^(Opening|$)' } }
try {
    Edited; [IO.File]::WriteAllText($text, 'from outside'); Launch -Keep
    Check 'a change made meanwhile is noticed' (Asked) 'not asked'; Answer 'n'
    $all = Everything; Check 'the tab has only the old bytes and its changes' ($all -ceq 'xold') "'$all'"
    Chord 0x11 0x53; Check 'saving asks' ((Asked) -and (Question) -match 'Another program changed') 'not asked'; Answer 'n'
    Check 'No leaves the other file, and is not followed by the next question' ((Read-All) -ceq 'from outside' -and -not (Asked 2500)) (Read-All)
    Chord 0x11 0x53; Answer 'y'; Check 'Yes replaces it' (WaitFor { (Title) -eq 'text.txt - Oxied' -and (Read-All) -ceq 'xold' }) "'$(Title)' '$(Read-All)'"
    $code = Quit

    Edited; Remove-Item $text; Launch -Keep; [void](Shown)
    $all = Everything; Check 'the changes to a deleted file are there, with its bytes' ($all -ceq 'xold') "'$all'"
    Check 'and it is named so' (WaitFor { (Status)[5] -eq 'Not on disk' }) "'$((Status) -join '|')'"
    Chord 0x11 0x53; Check 'it can be saved again' (WaitFor { (Test-Path $text) -and (Read-All) -ceq 'xold' -and (Title) -eq 'text.txt - Oxied' }) "'$(Title)'"
    $code = Quit

    Edited; Launch -Keep; [void](Shown); Chord 0x11 0x52
    Check 'reading the file again asks about the changes' (Asked) 'not asked'; Answer 'y'
    $done = WaitFor { (Title) -eq 'text.txt - Oxied' }; $all = Everything
    Check 'and gives the saved file' ($done -and $all -ceq 'old') "'$(Title)' '$all'"
    $code = Quit; Launch -Keep; [void](Shown); $all = Everything
    Check 'also after the next start' ($all -ceq 'old' -and (Title) -eq 'text.txt - Oxied') "'$(Title)' '$all'"
    $code = Quit; Remove-Item $text; Launch -Keep
    Check 'a tab whose file is gone says so' (WaitFor { (Status)[0] -match '^Failed' }) "'$((Status) -join '|')'"
    Chord 0x11 0x57; Check 'and closes without a question' (WaitFor { (TabNames).Count -eq 0 }) "$(TabNames)"
    $code = Quit

    # The copy of the old file is damaged, so its bytes cannot be trusted.
    Edited; $copy = @(Get-ChildItem $store -Filter *.base); Check 'there is one copy of the old file' ($copy.Count -eq 1) "$($copy.Count)"
    [IO.File]::WriteAllText($copy[0].FullName, 'bad'); Launch -Keep
    Check 'a damaged copy is told, and not shown' (WaitFor { (Status)[0] -match '^Failed: .*damaged' }) "'$((Status) -join '|')'"
    Choose 166; TypePath "$fx\changes.txt"
    Check 'the changes can still be written to a file' (WaitFor { (Test-Path "$fx\changes.txt") -and (Get-Content "$fx\changes.txt" -Raw) -match '\+ 78' }) "'$(Get-Content "$fx\changes.txt" -Raw -ErrorAction Ignore)'"
    Chord 0x11 0x57; Check 'closing the tab asks before it discards them' ((Asked) -and (Question) -match 'Discard') 'not asked'; Answer 'n'
    Check 'No keeps them' (@(Get-ChildItem $store -Filter *.journal).Count -eq 1) 'no journal'
    Chord 0x11 0x57; Answer 'y'; Check 'Yes does it' (WaitFor { @(Get-ChildItem $store -Filter *.journal).Count -eq 0 -and (TabNames).Count -eq 0 }) "$((Get-ChildItem $store).Name)"
    $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"
} catch { Check 'the script ran to its end' $false "$_ at line $($_.InvocationInfo.ScriptLineNumber)" }
finally { if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() } }
Remove-Item $fx, $TestData -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "$failures failure(s)"
exit $failures
