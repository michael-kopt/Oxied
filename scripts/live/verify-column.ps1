# M5: rectangles, the column editor and several selections, compared as bytes.
param([Parameter(Mandatory)][string]$Exe, [string]$Root)
. (Join-Path $PSScriptRoot 'guard.ps1')
if (-not $Root) { $Root = $TestWork }
Assert-TestPath $Root
. (Join-Path $PSScriptRoot 'common.ps1')
$fx = Join-Path $Root 'column-fixture'; $nl = "`r`n"
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue; [void][IO.Directory]::CreateDirectory($fx)
$Ctrl = 0x11; $Shift = 0x10; $Alt = 0x12; $End = 0x23; $HomeKey = 0x24; $Left = 0x25; $Up = 0x26; $Right = 0x27; $Down = 0x28
function Bytes([string]$path) { [Convert]::ToHexString([IO.File]::ReadAllBytes($path)) }
function Hex([string]$text) { [Convert]::ToHexString([Text.Encoding]::UTF8.GetBytes($text)) }
function Line { "'$((Status) -join '|')' '$($script:seen -replace "`r", '<' -replace "`n", '>' -replace "`t", '~')'" }
function Save { Chord $Ctrl 0x53; [void](WaitFor { (Title) -notmatch '^\*' -and (Status)[6] -eq '' }) }
function Copied { [Windows.Forms.Clipboard]::Clear(); Chord $Ctrl 0x43; [void](WaitFor { [Windows.Forms.Clipboard]::ContainsText() } 2000); [Windows.Forms.Clipboard]::GetText() }
$lines = 'aaaa', 'bb', '', 'cccc', 'dddd'; $col = "$fx\col.txt"; $plain = $lines -join $nl; [IO.File]::WriteAllText($col, $plain)
$rep = "$fx\rep.txt"; $cats = "cat dog cat`r`nCat scatter cat"; [IO.File]::WriteAllText($rep, $cats)
function Rect([int]$column, [int]$rows) { Chord $Ctrl $HomeKey; for ($i = 0; $i -lt $column; $i++) { Chord @() $Right }; for ($i = 1; $i -lt $rows; $i++) { Chord $Alt, $Shift $Down } }
function Picked([string]$want) { WaitFor { (Status)[3] -match $want } }
try {
    Launch $col; [void](WaitOpened 'col.txt')
    Rect 3 4; (Picture 'column-rect').Dispose(); Check 'a rectangle crosses short lines' (Picked '^4 selections') (Line)
    Keys 'xy'; Check 'typing goes into every row' (Has ('aaaxya', 'bb xy', '   xy', 'cccxyc', 'dddd' -join $nl)) (Line)
    Chord $Ctrl 0x5A; Check 'and is one step' ((WaitFor { (Title) -notmatch '^\*' }) -and (Has $plain)) (Line)
    Rect 3 5; Chord $Alt 0x43; if (-not (Asked)) { throw 'no column editor' }; Start-Sleep -Milliseconds 300
    [Windows.Forms.SendKeys]::SendWait('%n%f8%s1%w2%z'); (Picture 'column-editor' ([W]::GetLastActivePopup($main))).Dispose(); [Windows.Forms.SendKeys]::SendWait('{ENTER}'); [void](WaitFor { (Title) -match '^\*' }); Save
    $want = Hex ('aaa08a', 'bb 09', '   10', 'ccc11c', 'ddd12d' -join $nl)
    Check 'a rectangle is filled with numbers' ((Bytes $col) -eq $want) (Bytes $col)
    Chord $Ctrl 0x5A; [void](WaitFor { (Title) -match '^\*' }); Save
    Check 'and undo gives the same bytes as before' ((Bytes $col) -eq (Hex $plain)) (Bytes $col)
    Rect 0 2; Chord $Alt 0x43; if (-not (Asked)) { throw 'no column editor' }; Start-Sleep -Milliseconds 300
    [Windows.Forms.SendKeys]::SendWait('%t{TAB}> {ENTER}')
    Check 'or with a text' (Has ('> aaaa', '> bb', '', 'cccc', 'dddd' -join $nl)) (Line); Chord $Ctrl 0x5A
    Chord $Ctrl $HomeKey; Chord $Alt, $Shift 0x42; Chord @() $Down; Chord @() $Right; Chord @() $Right; Chord $Alt, $Shift 0x42; $got = Copied
    Check 'a rectangle is begun and ended' ($got -ceq "aa$($nl)bb") "'$got' $(Line)"
    Chord @() 0x2E; Check 'and deleted' (Has ('aa', '', '', 'cccc', 'dddd' -join $nl)) (Line); Chord $Ctrl 0x5A
    [void][W]::Front($main); [void][W]::SetThreadDpiAwarenessContext(-4); $r = [W+RECT]::new(); [void][W]::GetWindowRect($textView, [ref]$r)
    [W]::keybd_event($Alt, 0, 0, [UIntPtr]::Zero); [void][W]::SetCursorPos($r.L + 90, $r.T + 12); Start-Sleep -Milliseconds 50; [W]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
    foreach ($y in 20, 40, 60) { [void][W]::SetCursorPos($r.L + 90 + $y / 2, $r.T + $y); Start-Sleep -Milliseconds 60 }
    [W]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero); [W]::keybd_event($Alt, 0, 2, [UIntPtr]::Zero)
    Check 'Alt and the mouse select one, too' (Picked '^[3-5] selections') (Line); (Picture 'column-mouse').Dispose()
    Chord @() 0x1B; Check 'Escape leaves one caret' (WaitFor { (Status)[3] -notmatch 'selections' }) (Line)
    Menu 'Selection/Column Mode…'; Check 'the menu explains it' ((Asked) -and (Question) -match 'Alt and drag') 'no message'; Dismiss 0x0D
    $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"

    Launch $rep; [void](WaitOpened 'rep.txt'); $every = 'Selection/Multi-select All'; $next = 'Selection/Multi-select Next/Match Case & Whole Word'
    foreach ($row in @('Ignore Case & Whole Word', 5), @('Match Case Only', 4), @('Match Whole Word Only', 4), @('Match Case & Whole Word', 3)) {
        Chord $Ctrl $HomeKey; Menu "$every/$($row[0])"; Check "all: $($row[0])" (Picked "^$($row[1]) selections") (Line)
    }
    (Picture 'column-matches').Dispose(); Keys 'bird'; Save
    Check 'repeated words are edited at once' ((Bytes $rep) -eq (Hex "bird dog bird`r`nCat scatter bird")) (Bytes $rep)
    Chord $Ctrl 0x5A; [void](WaitFor { (Title) -match '^\*' }); Save
    Check 'and undo gives the same bytes as before' ((Bytes $rep) -eq (Hex $cats)) (Bytes $rep)
    Chord $Ctrl $HomeKey; Menu $next; Check 'the next match is added' (Picked '^2 selections') (Line)
    Menu 'Selection/Undo the Latest Added Multi-Select'; Check 'and taken away, without an edit' ((Picked '^3 selected') -and (Title) -notmatch '^\*') (Line)
    Menu $next; Menu 'Selection/Skip Current & Go to Next Multi-select'; [void](Picked '^2 selections'); Keys 'x'
    Check 'one can be skipped' (Has "x dog cat`r`nCat scatter x") (Line)
    Chord $Ctrl 0x5A; $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"
} catch { Check 'the script ran to its end' $false "$_ at line $($_.InvocationInfo.ScriptLineNumber)"; try { (Picture "$([IO.Path]::GetFileNameWithoutExtension($PSCommandPath))-failed").Dispose() } catch {} }
finally { if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() } }
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "$failures failure(s)"
exit $failures
