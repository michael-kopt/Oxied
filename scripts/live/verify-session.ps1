# M3: tabs and changes that are there again after an exit or a crash.
param([Parameter(Mandatory)][string]$Exe, [string]$Root)
. (Join-Path $PSScriptRoot 'guard.ps1')
if (-not $Root) { $Root = $TestWork }
Assert-TestPath $Root
. (Join-Path $PSScriptRoot 'common.ps1')
$fx = Join-Path $Root 'session-fixture'
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue; [void][IO.Directory]::CreateDirectory($fx)
$text = "$fx\text.txt"; $big = "$fx\big.bin"; $other = "$fx\other.txt"; $store = "$TestData\Oxied\session"
[IO.File]::WriteAllText($text, "one`ntwo`nthree`n"); [IO.File]::WriteAllText($other, 'other')
$f = [IO.File]::Create($big); $f.SetLength(70MB); $f.Position = 100; $f.Write([Text.Encoding]::ASCII.GetBytes('marker')); $f.Close()
function Tabs { (TabNames) -join ',' }
function Back([string]$tabs) { WaitFor { (Tabs) -eq $tabs -and "$(Status)" -notmatch 'Opening' } }
function Files { @(Get-ChildItem $store -File | Where-Object Name -Match 'journal|base').Name }
try {
    Launch
    Chord 0x11 0x4E; Keys 'hello'; Chord @() 0x0D; Keys 'world'
    Check 'a new tab has a number and a mark' (WaitFor { (Tabs) -eq '*new 1' }) (Tabs)
    Chord 0x11 0x4E; Chord 0x11 0x4F; TypePath $text
    [void](WaitOpened 'text.txt'); Keys '1'; Chord @() 0x77; Chord 0x11 0x23
    Chord @(0x11, 0x10) 9; Chord @(0x11, 0x10) 9; Chord @() 0x26
    Check 'three tabs' (WaitFor { (Tabs) -eq '*new 1,new 2,*text.txt' }) (Tabs)
    $before = (Status)[2]
    $code = Quit; Check 'it closes without a question' ($code -eq 0) "exit=$code"
    Launch -Keep
    Check 'the tabs are there again' (Back '*new 1,new 2,*text.txt') (Tabs)
    Check 'the same one is active, with its caret' ((ActiveTab) -eq '*new 1' -and (WaitFor { (Status)[2] -eq $before })) "'$(ActiveTab)' '$((Status)[2])' '$before'"
    $all = Everything; Check 'a tab without a file has its text' ($all -ceq "hello`r`nworld") "'$all'"
    Chord 0x11 0x5A; Check 'undo starts anew' ((ViewText $textView) -match 'hello') "'$(ViewText $textView)'"
    Chord @(0x11, 0x10) 9
    Check 'the file has its changes and its view' ((WaitFor { (Title) -eq '*text.txt - Oxied' -and [W]::IsWindowVisible($hexView) }) -and (Status)[2] -match 'offset 15') "'$(Title)' '$((Status) -join '|')'"
    $all = Everything; Check 'and all bytes' (($all -replace '\s') -eq (([Text.Encoding]::ASCII.GetBytes("1one`ntwo`nthree`n") | ForEach-Object { '{0:X2}' -f $_ }) -join '')) "'$all'"
    Check 'the file itself is as it was' ([IO.File]::ReadAllText($text) -ceq "one`ntwo`nthree`n") 'changed'

    $second = Start-Program $other -Keep
    Check 'a second start ends by itself' ($second.WaitForExit(5000) -and $second.ExitCode -eq 0) 'still running'
    Check 'and its file opens in the first window' (WaitFor { (Tabs) -eq '*new 1,new 2,*text.txt,other.txt' }) (Tabs)
    Chord 0x11 0x57; Chord 0x11 0x57
    Check 'closing a tab with changes asks' (Asked) 'not asked'
    Answer 'n'; [void](WaitFor { (Tabs) -eq '*new 1,new 2' }); Chord 0x11 0x57; Chord 0x11 0x57; Answer 'n'
    Check 'nothing is kept of what was given up' (WaitFor { (Files).Count -eq 0 }) "$(Files)"
    $code = Quit; Launch -Keep; Start-Sleep -Milliseconds 300
    Check 'closed tabs stay closed' ((TabNames).Count -eq 0) (Tabs)

    # The end comes without warning.
    Chord 0x11 0x4E; $sent = ''; $sw = [Diagnostics.Stopwatch]::StartNew(); $at = @()
    while ($sw.ElapsedMilliseconds -lt 5000) { $c = [char](97 + $sent.Length % 26); [void][W]::PostMessage($textView, 0x102, [int]$c, 0); $sent += $c; $at += $sw.ElapsedMilliseconds; Start-Sleep -Milliseconds 20 }
    $end = $sw.ElapsedMilliseconds; $p.Kill(); $p.WaitForExit()
    Launch -Keep; [void](Back '*new 1'); $all = Everything
    $lost = if ($all.Length -lt $sent.Length) { $end - $at[$all.Length] } else { 0 }
    Write-Host "INFO a crash cost the last $lost ms of typing"
    Check 'after a crash at most two seconds are missing' ($all.Length -gt 0 -and $sent.StartsWith($all) -and $lost -le 2000) "$($all.Length) of $($sent.Length), $lost ms"
    Chord 0x11 0x57; Answer 'n'

    # A file that is too large to be copied.
    Chord 0x11 0x4F; TypePath $big; [void](WaitOpened 'big.bin'); GoTo '100'; Keys '4142'; [void](WaitFor { (BytesAt 100 2) -eq 'AB' }); Start-Sleep 2
    $p.Kill(); $p.WaitForExit(); Launch -Keep
    Check 'changes to a large file come back' ((Back '*big.bin') -and (WaitFor { (BytesAt 100 6) -eq 'ABrker' })) "'$(BytesAt 100 6)'"
    $refused = $false; try { [IO.File]::OpenWrite($big).Close() } catch { $refused = $true }
    Check 'and nobody else can write to it' $refused 'it was opened for writing'
    $code = Quit; [IO.File]::Move($big, "$fx\moved.bin"); $f = [IO.File]::Create($big); $f.SetLength(70MB); $f.Close()
    Launch -Keep
    Check 'another file with its name is not taken for it' (WaitFor { (Status)[0] -match '^Failed: .*not the one that was edited' }) "'$((Status) -join '|')'"
    (Picture 'session-conflict').Dispose()
    Choose 166; TypePath "$fx\changes.txt"
    Check 'the changes can be written to a file' (WaitFor { (Test-Path "$fx\changes.txt") -and (Get-Content "$fx\changes.txt" -Raw) -match '@ 100 -2 \+2\s+\+ 41 42' }) "'$(Get-Content "$fx\changes.txt" -Raw -ErrorAction Ignore)'"
    Choose 167; TypePath $big
    Check 'the wrong file is refused' ((Asked) -and (Question) -match 'cannot be used') "'$(Question)'"; Dismiss 0x0D
    Choose 167; TypePath "$fx\moved.bin"
    Check 'the right one is taken' (WaitFor { (Title) -eq '*moved.bin - Oxied' -and (BytesAt 100 6) -eq 'ABrker' }) "'$(Title)'"
    $code = Quit; Launch -Keep
    Check 'also after the next start' ((Back '*moved.bin') -and (WaitFor { (BytesAt 100 6) -eq 'ABrker' })) (Tabs)
    $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"

    # A journal that cannot be read is kept.
    $journal = Get-ChildItem $store -Filter *.journal | Select-Object -First 1; [IO.File]::WriteAllText($journal.FullName, 'nonsense')
    Launch -Keep
    Check 'a damaged journal is told' ((Asked) -and (Question) -match 'cannot be read') 'not told'; Dismiss 0x0D
    Check 'and kept' (Test-Path "$($journal.FullName).damaged") "$((Get-ChildItem $store).Name)"
    Check 'the file is shown as it is' (WaitFor { (Title) -eq 'moved.bin - Oxied' -and (BytesAt 100 6) -eq 'marker' }) "'$(Title)'"
    $code = Quit
    Launch '--no-session'; Chord 0x11 0x4E; Keys 'secret'; Start-Sleep 2
    Check 'without a session nothing is written' (-not (Test-Path $store)) 'there is a folder'
    [void][W]::PostMessage($main, 0x10, 0, 0); Check 'and closing asks' (Asked) 'not asked'; Answer 'y'; [void]$p.WaitForExit(5000)
} catch { Check 'the script ran to its end' $false "$_ at line $($_.InvocationInfo.ScriptLineNumber)" }
finally { if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() }; if ($lock) { $lock.Close() } }
Remove-Item $fx, $TestData -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "$failures failure(s)"
exit $failures
