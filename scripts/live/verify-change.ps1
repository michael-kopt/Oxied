# M2: files that other programs change, shorten, replace or delete, before and
# after the first edit. Old and new bytes must never mix.
param([Parameter(Mandatory)][string]$Exe, [string]$Root)
. (Join-Path $PSScriptRoot 'guard.ps1')
if (-not $Root) { $Root = $TestWork }
Assert-TestPath $Root
. (Join-Path $PSScriptRoot 'common.ps1')
$fx = Join-Path $Root 'change-fixture'
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue; [void][IO.Directory]::CreateDirectory($fx)
$text = "$fx\text.txt"; $big = "$fx\big.bin"
$old = -join (1..3000 | ForEach-Object { "old $_`n" }); $new = -join (1..3000 | ForEach-Object { "new $_`n" })
[IO.File]::WriteAllText($text, $old)
$f = [IO.File]::Create($big); $f.SetLength(65MB); $f.Close()
function First { ((ViewText $textView) -split "`n")[0].Trim() }
function State { (Status)[6] }
try {
    Launch $text
    [void](WaitOpened 'text.txt'); GoTo ':2000'; [void](WaitFor { (Status)[2] -match '^Line 2,000' })
    [IO.File]::WriteAllText($text, $new)
    Check 'a change is noticed and asked about' (Asked) 'not asked'
    (Picture 'change-asked').Dispose(); Answer 'y'
    Check 'the new content is read, at the same place' (WaitFor { (AtCaret $textView 'Line').Trim() -eq 'new 2000' }) "'$((AtCaret $textView 'Line').Trim())'"
    $all = Everything; Check 'all of it' ($all -ceq $new) "length=$($all.Length)"
    [IO.File]::WriteAllText($text, $new.Substring(0, 9000)); Answer 'n'
    Check 'after No the status bar still says it' (WaitFor { (State) -eq 'Changed on disk' }) "'$(State)'"
    Check 'and it is not asked again' (-not (Asked 2500)) 'asked again'
    Chord 0x11 0x52
    Check 'Ctrl+R reads the shorter file' (WaitFor { (State) -eq '' -and (Status)[1] -match '^9,000 ' }) "status='$((Status) -join '|')'"
    [IO.File]::WriteAllText("$text.new", $old); [IO.File]::Replace("$text.new", $text, [NullString]::Value)
    Check 'a file put in its place is noticed' (Asked) 'not asked'
    Answer 'y'; Chord 0x11 0x24
    Check 'and read' (WaitFor { (First) -eq 'old 1' }) "'$(First)'"

    Keys 'x'; [void](WaitFor { (First) -eq 'xold 1' })
    [IO.File]::WriteAllText($text, $new)
    Check 'a change after an edit is asked about, too' (Asked) 'not asked'
    Answer 'n'
    $all = Everything; Check 'the edited file has only old content' ($all -ceq "x$old") "length=$($all.Length) '$($all.Substring(0, 20))'"
    Chord 0x11 0x5A
    $all = Everything; Check 'and undo gives the old file' ($all -ceq $old) "length=$($all.Length)"
    Chord 0x11 0x52; [void](WaitFor { (State) -eq '' }); Options '%r'; [IO.File]::WriteAllText($text, $old); Chord 0x11 0x24
    Check 'a file can be read again without asking' ((WaitFor { (First) -eq 'old 1' }) -and [W]::IsWindowEnabled($main)) "'$(First)'"
    Remove-Item $text
    Check 'a deleted file is still shown, and named so' ((WaitFor { (State) -eq 'Not on disk' }) -and (First) -eq 'old 1') "'$(State)' '$(First)'"
    $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"

    $writer = [IO.File]::Open($big, 'Open', 'ReadWrite', 'ReadWrite')
    Launch $big
    [void](WaitOpened 'big.bin'); Keys '41'
    Check 'a large file that is being written is asked about' (Asked) 'not asked'
    (Picture 'change-busy').Dispose(); Answer 'n'; Keys '41'
    Check 'No leaves it for reading only' (WaitFor { (Status)[2] -match 'reading only' }) "status='$((Status) -join '|')'"
    $code = Quit; Check 'it closes cleanly after that' ($code -eq 0) "exit=$code"
    Launch $big
    [void](WaitOpened 'big.bin'); Keys '41'; Answer 'y'
    Check 'Yes copies it, and then it can be edited' (WaitFor { Keys '42'; (BytesAt 0 1) -eq 'B' } 20000) "'$(BytesAt 0 1)' status='$((Status) -join '|')'"
    $writer.Position = 0; $writer.WriteByte(90); $writer.Flush(); $writer.Close(); Answer 'n'; Chord 0x11 0x5A; Chord 0x11 0x24
    Check 'the copy keeps the old bytes' (WaitFor { (BytesAt 8 1) -eq [string][char]0 }) "'$(BytesAt 0 1)'"
    $p.Kill(); $p.WaitForExit()

    Launch $big
    [void](WaitOpened 'big.bin'); Keys '4142'; [void](WaitFor { (BytesAt 0 2) -eq 'AB' })
    $refused = $false; try { [IO.File]::OpenWrite($big).Close() } catch { $refused = $true }
    Check 'while it is edited nobody else can write to it' $refused 'it was opened for writing'
    1..2 | ForEach-Object { Chord 0x11 0x5A }; [void](WaitFor { (Title) -eq 'big.bin - Oxied' })
    $code = Quit; Check 'it closes cleanly at the end' ($code -eq 0) "exit=$code"
    $free = $true; try { [IO.File]::OpenWrite($big).Close() } catch { $free = $false }
    Check 'and lets go of the file' $free 'still locked'
} catch { Check 'the script ran to its end' $false "$_ at line $($_.InvocationInfo.ScriptLineNumber)" }
finally { if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() } }
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "$failures failure(s)"
exit $failures
