# M1: moving, selecting and scrolling in both views, wrapping, encodings, and
# what a screen reader gets.
param([Parameter(Mandatory)][string]$Exe, [string]$Root)
. (Join-Path $PSScriptRoot 'guard.ps1')
if (-not $Root) { $Root = $TestWork }
Assert-TestPath $Root
. (Join-Path $PSScriptRoot 'common.ps1')
$fx = Join-Path $Root 'views-fixture'; Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue
[void][IO.Directory]::CreateDirectory($fx)
$text = "$fx\lines.txt"; $wide = "$fx\wide.txt"; $old = "$fx\old.txt"; $utf16 = "$fx\utf16.txt"
[IO.File]::WriteAllText($text, (-join (1..500 | ForEach-Object { "line $_`r`n" })))
[IO.File]::WriteAllText($wide, ('word ' * 100) + "`nπ and 漢字 and 😀.`n")
[IO.File]::WriteAllBytes($old, [byte[]](0xCF, 0xF0, 0xE8, 0x0A))
[IO.File]::WriteAllText($utf16, "Grüße`nline two`n", [Text.Encoding]::Unicode)
function Line { (AtCaret $textView 'Line').Trim() }
function First($view) { ((ViewText $view) -split "`n")[0].Trim() }
# Chooses from the menu, by its number; the menu itself is as Windows makes it.
function Choose([int]$id) { [void][W]::PostMessage($main, 0x111, $id, 0); Start-Sleep -Milliseconds 150 }
try {
    Launch $text
    Check 'text opens in the text view' ((WaitOpened 'lines.txt') -and [W]::IsWindowVisible($textView) -and -not [W]::IsWindowVisible($hexView)) "title='$(Title)'"
    Check 'at its first line' ((Line) -eq 'line 1' -and (WaitFor { (Status)[2] -eq 'Line 1, offset 0 (0x0)' })) "line='$(Line)' status='$((Status) -join '|')'"
    1..3 | ForEach-Object { Chord @() 0x28 }
    Check 'Down moves by lines' (WaitFor { (Line) -eq 'line 4' }) "'$(Line)'"
    Chord @() 0x23
    Check 'End goes to the end of the line' (WaitFor { (AtCaret $textView) -eq "`n" }) "'$(AtCaret $textView)'"
    Chord @() 0x27
    Check 'Right steps over CR and LF at once' (WaitFor { (Line) -eq 'line 5' -and (AtCaret $textView) -eq 'l' }) "'$(Line)' '$(AtCaret $textView)'"
    Chord 0x10 0x23
    Check 'Shift+End selects' ((WaitFor { (Selected $textView) -eq 'line 5' }) -and (Status)[3] -eq '6 selected (0x6)') "'$(Selected $textView)' status='$((Status) -join '|')'"
    Chord @() 0x22
    Check 'Page Down moves on by a page and drops the selection' ((WaitFor { (Status)[3] -eq '' }) -and (First $textView) -ne 'line 1') "first='$(First $textView)'"
    Chord 0x11 0x23
    Check 'Ctrl+End shows the last line at the bottom' (WaitFor { (ViewText $textView) -match 'line 500\r?\n$' }) "'$(First $textView)'"
    Chord 0x11 0x24
    Check 'Ctrl+Home goes back to the start' (WaitFor { (First $textView) -eq 'line 1' }) "'$(First $textView)'"

    Mouse $textView 200 200 -120
    Check 'the wheel scrolls three lines' (WaitFor { (First $textView) -eq 'line 4' }) "'$(First $textView)'"
    Check 'but leaves the caret' ((Status)[2] -eq 'Line 1, offset 0 (0x0)') "status='$((Status) -join '|')'"
    foreach ($turns in -1, -1, 3, -2, -5, 2, -9) { Mouse $textView 200 200 (120 * $turns) }
    $left = Leftovers 'views-text'; Check 'scrolled text looks as if painted anew' ($left -eq 0) "$left pixels"
    Chord 0x11 0x24; Mouse $textView 200 200 -120
    $wanted = (Pattern $textView).DocumentRange.FindText('line 10', $false, $false); $r = $wanted.GetBoundingRectangles()[0]
    [void][W]::SetThreadDpiAwarenessContext(-4)
    $view = [W+RECT]::new(); [void][W]::GetWindowRect($textView, [ref]$view)
    Mouse $textView ($r.X + $r.Width * 5 / 7 + 2 - $view.L) ($r.Y + $r.Height / 2 - $view.T)
    Check 'a click puts the caret where screen readers find the text' (WaitFor { (Line) -eq 'line 10' -and (AtCaret $textView) -eq '1' }) "'$(Line)' '$(AtCaret $textView)'"
    $wanted.Select()
    Check 'a screen reader can select' (WaitFor { (Selected $textView) -eq 'line 10' }) "'$(Selected $textView)'"

    Chord @() 0x77
    Check 'F8 shows the same selection as bytes' (WaitFor { [W]::IsWindowVisible($hexView) -and (Selected $hexView) -match '6C l, .*69 i, .*6E n, .*65 e, .*20  , .*31 1, .*30 0, ' }) "'$(Selected $hexView)'"
    Check 'and hides the text' (-not [W]::IsWindowVisible($textView)) 'visible'
    Choose 120
    Check 'rows can have 8 bytes' (WaitFor { ((ViewText $hexView) -split "`n")[1] -match '^0000[0-9A-F]{3}8: ' -or ((ViewText $hexView) -split "`n")[0] -match '^0000[0-9A-F]{3}8: ' }) "'$(First $hexView)'"
    Choose 121; Choose 132; (Picture 'views-groups').Dispose(); Choose 130
    Chord @() 0x78
    Check 'F9 shows both' (WaitFor { [W]::IsWindowVisible($hexView) -and [W]::IsWindowVisible($textView) }) 'not both'
    Chord 0x11 0x23
    Check 'both follow the caret' (WaitFor { (ViewText $textView) -match 'line 500' -and (ViewText $hexView) -match '35 5, 30 0, 30 0, 0D, 0A' }) "'$(First $textView)' '$(First $hexView)'"
    $before = [Windows.Automation.AutomationElement]::FocusedElement.Current.Name; Chord @() 0x75
    Check 'F6 changes sides' (WaitFor { $now = [Windows.Automation.AutomationElement]::FocusedElement.Current.Name; $now -ne $before -and $now -like '* view' }) "from '$before' to '$now'"
    (Picture 'views-split').Dispose()
    Chord 0x11 0x24; Chord 0x10 0x22; foreach ($turns in -1, -2, 1, 4, -3, -1, -20) { Mouse $hexView 200 200 (120 * $turns) }
    $left = Leftovers 'views-both'; Check 'and so do both views together' ($left -eq 0) "$left pixels"
    $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"

    Launch $wide
    [void](WaitOpened 'wide.txt')
    Chord @() 0x23
    Check 'the view follows the caret sideways' (WaitFor { $r = (Pattern $textView).GetSelection()[0]; $r.ExpandToEnclosingUnit('Character'); $b = $r.GetBoundingRectangles(); $v = [W+RECT]::new(); [void][W]::GetWindowRect($textView, [ref]$v); $b.Count -and $b[0].X -gt $v.L -and $b[0].X -lt $v.R }) 'the caret is outside'
    Chord 0x12 0x5A
    $lines = { $r = (Pattern $textView).DocumentRange; $r.MoveEndpointByUnit('Start', 'Line', 999) }
    Check 'Alt+Z wraps the line' (WaitFor { (& $lines) -gt 4 }) "lines=$(& $lines)"
    Check 'all of whose text is there' ((ViewText $textView).StartsWith('word ' * 100)) "'$(First $textView)'"
    Check 'and characters outside ASCII' ((ViewText $textView).Contains('π and 漢字 and 😀.')) "'$(ViewText $textView)'"
    (Picture 'views-wide').Dispose()
    $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"

    Launch $old, $utf16
    Check 'UTF-16 is recognized' ((WaitOpened 'utf16.txt') -and (Status)[4] -eq 'UTF-16 LE' -and (First $textView) -eq 'Grüße') "status='$((Status) -join '|')' first='$(First $textView)'"
    Chord 0x11 0x09
    Check 'and text that is not UTF-8' ((WaitOpened 'old.txt') -and (Status)[4] -eq 'Windows-1252' -and (First $textView) -eq 'Ïðè') "status='$((Status) -join '|')' first='$(First $textView)'"
    Choose 140
    Check 'another encoding can be chosen' (WaitFor { (Status)[4] -eq 'UTF-8' -and (First $textView) -eq ([string][char]0xFFFD * 3) }) "first='$(First $textView)'"
    $code = Quit; Check 'it closes cleanly after that' ($code -eq 0) "exit=$code"
} catch { Check 'the script ran to its end' $false "$_ at line $($_.InvocationInfo.ScriptLineNumber)" }
finally { if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() } }
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "$failures failure(s)"
exit $failures
