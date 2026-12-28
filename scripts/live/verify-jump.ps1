# M1: any place of a huge file is there at once, long before its lines are
# counted, and "Go to" understands what it says it does.
param([Parameter(Mandatory)][string]$Exe, [string]$Root)
. (Join-Path $PSScriptRoot 'guard.ps1')
if (-not $Root) { $Root = $TestWork }
Assert-TestPath $Root
. (Join-Path $PSScriptRoot 'common.ps1')
& (Join-Path $PSScriptRoot 'make-fixtures.ps1') | ForEach-Object { Write-Host "INFO $_" }
$huge = "$TestFixtures\huge.bin"; $line = "$TestFixtures\line.txt"
$markers = Import-Csv "$TestFixtures\markers.csv"
$fx = Join-Path $Root 'jump-fixture'; Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue
[void][IO.Directory]::CreateDirectory($fx)
$text = "$fx\numbered.txt"; [IO.File]::WriteAllText($text, (-join (1..60000 | ForEach-Object { "line $_`n" })))
function Offset { if ((Status)[2] -match '([\d,]+) \(0x') { [long]($Matches[1] -replace ',') } else { -1 } }
try {
    Launch $huge
    Check 'a file of 2 TiB opens as hex' ((WaitOpened 'huge.bin') -and [W]::IsWindowVisible($hexView) -and -not [W]::IsWindowVisible($textView)) "title='$(Title)'"
    Check 'with its exact length' ((Status)[1] -eq '2,199,023,255,552 bytes (0x20000000000)') "status='$((Status) -join '|')'"
    Chord @() 0x78
    Check 'split view shows both' (WaitFor { [W]::IsWindowVisible($hexView) -and [W]::IsWindowVisible($textView) }) 'not both visible'
    foreach ($m in $markers) {
        $at = [long]$m.offset
        GoTo ('0x{0:X}' -f $at)
        $ok = WaitFor { (Offset) -eq $at -and (BytesAt $at 16) -ceq $m.text }
        Check "hex shows the marker at $at" $ok "offset=$(Offset) bytes='$(BytesAt $at 16)'"
        Check 'and so does the text' (WaitFor { (ViewText $textView).Contains($m.text) }) "caret at '$(AtCaret $textView)'"
        if ($at -eq 1099511627824) { (Picture 'jump-split').Dispose() }
    }
    Check 'while lines are still being counted' ((Status)[6] -like 'Counting lines * %') "status='$((Status) -join '|')'"
    Chord 0x11 0x23
    Check 'Ctrl+End goes to the end' (WaitFor { (Offset) -eq 2TB }) "offset=$(Offset)"
    Check 'whose row is the last one' ((ViewText $hexView).TrimEnd() -match '\n1FFFFFFFFF0: [^\n]+$') "text='$((ViewText $hexView) -split "`n" | Select-Object -Last 2)'"
    GoTo 'end-16'; Check 'end-16 counts from the end' (WaitFor { (Offset) -eq 2TB - 16 }) "offset=$(Offset)"
    GoTo '-0x10'; Check '-0x10 counts from the caret' (WaitFor { (Offset) -eq 2TB - 32 }) "offset=$(Offset)"
    GoTo '+16'; Check 'and so does +16' (WaitFor { (Offset) -eq 2TB - 16 }) "offset=$(Offset)"
    GoTo '1,099,511,627,824'; Check 'decimal places may have commas' (WaitFor { (Offset) -eq 1TB + 48 }) "offset=$(Offset)"
    Check 'the byte at the caret can be read' ((AtCaret $hexView) -ceq '10000000030: 40 @, ') "'$(AtCaret $hexView)'"
    Chord @() 0x27
    Check 'and the next one' (WaitFor { (AtCaret $hexView) -ceq '30 0, ' }) "'$(AtCaret $hexView)'"
    GoTo 'nonsense'; Start-Sleep -Milliseconds 200
    Check 'a mistake keeps the dialog open' ([W]::GetForegroundWindow() -ne $main) 'it closed'
    [Windows.Forms.SendKeys]::SendWait('{ESC}')
    Check 'Escape leaves without moving' ((WaitFor { [W]::GetForegroundWindow() -eq $main }) -and (Offset) -eq 1TB + 49) "offset=$(Offset)"
    $code = Quit; Check 'it closes at once while it counts' ($code -eq 0) "exit=$code"

    Launch $line
    Check 'a line larger than the cache opens as text' ((WaitOpened 'line.txt') -and [W]::IsWindowVisible($textView)) "title='$(Title)'"
    foreach ($at in 150000000, 16, 209715184) {
        GoTo "$at"; $want = '{0:X15}' -f ($at - $at % 16)
        Check "its word at $at is right" (WaitFor { (Offset) -eq $at -and (AtCaret $textView 'Word').Trim() -ceq $want }) "'$((AtCaret $textView 'Word').Trim())', not '$want'"
    }
    GoTo '100000000'; Chord 0x12 0x5A
    Check 'and when it wraps' (WaitFor { (AtCaret $textView 'Word').Trim() -ceq '000000005F5E100' }) "'$(AtCaret $textView 'Word')'"
    # No character is narrower than 5 pixels, and no row lower than 10.
    $v = [W+RECT]::new(); [void][W]::GetWindowRect($textView, [ref]$v); $most = ($v.R - $v.L) / 5 * ($v.B - $v.T) / 10; $long = (Pattern $textView).GetVisibleRanges()[0].GetText(-1).Length
    Check 'in rows that fit the window' ($long -lt $most) "$long characters, not under $most"
    (Picture 'jump-line').Dispose()
    $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"

    Launch $text
    [void](WaitOpened 'numbered.txt')
    GoTo ':54321'
    Check 'a line number leads to its line' (WaitFor { (AtCaret $textView 'Line').Trim() -eq 'line 54321' }) "'$(AtCaret $textView 'Line')'"
    Check 'which the status bar names' (WaitFor { (Status)[2] -like 'Line 54,321, *' }) "status='$((Status) -join '|')'"
    GoTo ':99999'
    Check 'a line that is not there says so' (WaitFor { (Status)[2] -eq 'The last line is 60001' }) "status='$((Status) -join '|')'"
    $code = Quit; Check 'it closes cleanly after that' ($code -eq 0) "exit=$code"
} catch { Check 'the script ran to its end' $false "$_ at line $($_.InvocationInfo.ScriptLineNumber)" }
finally { if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() } }
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "$failures failure(s)"
exit $failures
