# Section 6 of the plan: the release scenario, from the first start to a patch
# that is cut off.
param([Parameter(Mandatory)][string]$Exe, [string]$Root)
. (Join-Path $PSScriptRoot 'guard.ps1')
if (-not $Root) { $Root = $TestWork }
Assert-TestPath $Root
. (Join-Path $PSScriptRoot 'common.ps1')
$fx = Join-Path $Root 'scenario-fixture'
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue; [void][IO.Directory]::CreateDirectory($fx)
$Ctrl = 0x11; $Shift = 0x10; $HomeKey = 0x24; $End = 0x23; $Alt = 0x12
function Paste([string]$text) { [Windows.Forms.Clipboard]::SetText($text); Chord $Ctrl 0x56 }
function State { "'$((Status) -join '|')'" }
$toml = "$fx\set.toml"; $old = "$fx\old.txt"; $dump = "$fx\dump.bin"; [long]$len = 2TB; [long]$at = 1TB + 48
$emoji = [char]::ConvertFromUtf32(0x1F600); $rocket = [char]::ConvertFromUtf32(0x1F680); $first = "name = ""x$emoji""`nport = 1`n"
[Text.Encoding]::RegisterProvider([Text.CodePagesEncodingProvider]::Instance); $cyrillic = [Text.Encoding]::GetEncoding(1251)
$russian = -join [char[]](0x41F, 0x440, 0x438, 0x432, 0x435, 0x442, 0x20, 0x43C, 0x438, 0x440); $bye = -join [char[]](0x41F, 0x43E, 0x43A, 0x430); $line = "$russian, " * 40 + "`r`n"
function Disk([string]$path, [long]$from, [int]$count) { $f = [IO.File]::Open($path, 'Open', 'Read', 'ReadWrite, Delete'); $b = [byte[]]::new($count); $f.Position = $from; [void]$f.Read($b); $f.Close(); [Convert]::ToHexString($b) }
function Tab([string]$name) { foreach ($i in 1..6) { if (WaitFor { (Title) -match [regex]::Escape($name) } 400) { return }; Chord $Ctrl 0x09 }; throw "no tab $name" }
function At([long]$offset) { WaitFor { (Status)[2] -match ('0x{0:X}\)' -f $offset) } }
$marker = [Text.Encoding]::ASCII.GetBytes('MARKER-0123456789'); $mark = [Convert]::ToHexString($marker)
function Make-Dump { [IO.File]::WriteAllBytes($dump, [byte[]]@(0)); fsutil sparse setflag $dump | Out-Null; $f = [IO.File]::Open($dump, 'Open', 'ReadWrite'); $f.SetLength($len); foreach ($p in $at, ($len - 17)) { $f.Position = $p; $f.Write($marker) }; $f.Close() }
function Untouched { [IO.File]::ReadAllText($toml) -ceq $first -and [IO.File]::ReadAllText($old, $cyrillic) -ceq $line -and (Disk $dump $at 17) -eq $mark }
function Everywhere([string]$when) {
    Check "$when the four tabs are there, not saved" (WaitFor { ((TabNames) -join '|') -eq '*set.toml|*old.txt|*new 1|*dump.bin' }) ((TabNames) -join '|')
    Tab 'dump.bin'; Check '  the dump at its place, with its bytes' ((At ($at + 4)) -and (BytesAt $at 17) -ceq 'ABCDER-0123456789') "$(State) '$(BytesAt $at 17)'"
    Tab 'old.txt'; Check '  the encoding' ((Status)[4] -match '1251') (State); Check '  the changed word' ((Everything) -ceq $script:edited) ''
    Tab 'new 1'; Check '  the numbered column' ((Everything) -ceq $script:numbered) "'$(Everything)'"
    Tab 'set.toml'; Check '  the emoji' ((Everything) -replace "`r" -ceq ($first.Replace($emoji, $rocket))) (Everything)
}
try {
    [IO.File]::WriteAllText($toml, $first); [IO.File]::WriteAllText($old, $line, $cyrillic); Make-Dump
    # 1 and 2
    Launch $toml; [void](WaitOpened 'set.toml'); $q = Start-Process $Exe "`"$old`"" -PassThru -Environment @{ LOCALAPPDATA = $TestData; APPDATA = $TestData }; [void](WaitOpened 'old.txt')
    if ((Status)[4] -notmatch '1251') { Choose 218 }; Check 'the Cyrillic file can be read' (WaitFor { (Status)[4] -match '1251' -and (ViewText $textView) -match $russian }) (State)
    Chord $Ctrl, $Shift 0x27; Paste "$bye "; $script:edited = $bye + $line.Substring(6); Check 'one word is changed in its encoding' ((Everything) -ceq $edited -and (Status)[4] -match '1251') (State)
    Chord $Ctrl 0x4E; foreach ($c in 'a', 'b', 'c') { if ($c -ne 'a') { Chord @() 0x0D }; Keys $c }; Chord $Ctrl $HomeKey; Chord $Alt, $Shift 0x28; Chord $Alt, $Shift 0x28
    Chord $Alt 0x43; if (-not (Asked)) { throw 'no column editor' }; Start-Sleep -Milliseconds 300; [Windows.Forms.SendKeys]::SendWait('%n%f1%s1%w2%z{ENTER}'); Start-Sleep -Milliseconds 300
    $script:numbered = "01a`r`n02b`r`n03c"; Check 'a column is numbered' ((Everything) -ceq $numbered) (Everything)
    Tab 'set.toml'; Chord $Ctrl $HomeKey; foreach ($i in 1..10) { Chord @() 0x27 }; Chord @() 0x08; Paste $rocket; Chord @() 0x78
    Check 'an emoji is changed, and its four bytes with it' (WaitFor { $b = BytesAt 9 4; ($b.ToCharArray() | ForEach-Object { '{0:X2}' -f [int]$_ }) -join ' ' -eq 'F0 9F 9A 80' }) (ViewText $hexView); (Picture 'scenario-emoji').Dispose()
    Chord @() 0x76; Chord $Ctrl $HomeKey; foreach ($i in 1..4) { Chord $Shift 0x27 }; [void](WaitFor { (Status)[3] -match '^4 selected' })
    # 3
    Chord $Ctrl 0x4F; TypePath $dump; [void](WaitOpened 'dump.bin'); GoTo "$at"; Check 'a marker above 1 TiB is there' (WaitFor { (BytesAt $at 17) -ceq 'MARKER-0123456789' }) (State)
    Keys '41424344'; Check 'four bytes are overwritten' (WaitFor { (BytesAt $at 17) -ceq 'ABCDER-0123456789' }) (BytesAt $at 17)
    Chord @() 0x76; Chord $Ctrl 0x5A; Chord @() 0x77; Check 'undone from the text view' (WaitFor { (BytesAt $at 17) -ceq 'MARKER-0123456789' }) (BytesAt $at 17)
    Chord $Ctrl 0x59; Check 'and redone from the hex view' ((WaitFor { (BytesAt $at 17) -ceq 'ABCDER-0123456789' }) -and (At ($at + 4))) (State)
    # 4
    $code = Quit; Check 'it closes without a question' ($code -eq 0) "exit=$code"; Check 'the files are as they were' (Untouched) ''
    Launch -Keep; Check 'the dump is in front again' (WaitFor { (Title) -match 'dump.bin' }) (Title); Tab 'set.toml'; Check 'what was selected is selected' (WaitFor { (Status)[3] -match '^4 selected' }) (State)
    Everywhere 'after a restart'; Tab 'set.toml'; Chord $Ctrl 0x5A; Start-Sleep -Milliseconds 400; Check 'there is nothing to undo' ((Everything) -match $rocket) (Everything)
    # 5
    Tab 'new 1'; Chord $Ctrl $End; Keys '!'; $script:numbered += '!'; Start-Sleep 3; $p.Kill(); $p.WaitForExit(); Launch -Keep; Everywhere 'after a crash'; Check 'the files are as they were' (Untouched) ''
    $code = Quit; [IO.File]::Move($dump, "$fx\aside.bin"); Make-Dump; Launch -Keep; Tab 'dump.bin'
    Check 'another dump in its place is refused' (WaitFor { (Status)[0] -match '^Failed: .*not the one that was edited' }) (State); (Picture 'scenario-replaced').Dispose()
    $code = Quit; Check 'and not written to' ((Disk $dump $at 17) -eq $mark) (Disk $dump $at 17); Remove-Item $dump; [IO.File]::Move("$fx\aside.bin", $dump); Launch -Keep; Everywhere 'with the right dump'
    # 6
    foreach ($name in 'set.toml', 'old.txt', 'new 1') {
        Tab $name; Chord $Ctrl, $Shift 0x53; $copy = "$fx\copy of $($name -replace 'new 1', 'new.txt')"; TypePath $copy; [void](WaitFor { (Title) -ceq "$(Split-Path $copy -Leaf) - Oxied" })
    }
    $copies = [IO.File]::ReadAllText("$fx\copy of set.toml"), [IO.File]::ReadAllText("$fx\copy of old.txt", $cyrillic), [IO.File]::ReadAllText("$fx\copy of new.txt")
    Check 'the copies are right' ($copies[0] -ceq $first.Replace($emoji, $rocket) -and $copies[1] -ceq $edited -and $copies[2] -ceq $numbered) "$copies"; Check 'and the files as they were' (Untouched) ''
    Tab 'dump.bin'; Choose 164; Check 'writing into the dump asks, with the numbers' ((Asked) -and (Question) -match '4 bytes') (Question); Answer 'y'; [void](WaitFor { (Title) -ceq 'dump.bin - Oxied' } 20000)
    $near = Disk $dump ($at - 65536) 131072; $want = '00' * 65536 + '41424344' + $mark.Substring(8) + '00' * (65536 - 17)
    Check 'only these four bytes changed' ($near -ceq $want -and (Disk $dump ($len - 17) 17) -eq $mark -and (Get-Item $dump).Length -eq $len) (Disk $dump $at 17); $code = Quit
    Launch -Keep -Stage 'patch-writing'; Tab 'dump.bin'; GoTo "$($at + 4)"; Keys '5A5A'; GoTo "$($len - 17)"; Keys '5A5A'; [void](WaitFor { (BytesAt ($len - 17) 2) -eq 'ZZ' }); Choose 164; Answer 'y'
    if (-not $p.WaitForExit(10000)) { throw 'it did not end' }; $cut = "$(Disk $dump $at 6) $(Disk $dump ($len - 17) 2)"
    Launch -Keep; Check 'a patch that was cut off is asked about' ((Asked) -and (Question) -match 'Some are in the file') $cut; Answer 'y'
    Check 'and finished' (WaitFor { (Disk $dump $at 8) -eq '414243445A5A2D30' -and (Disk $dump ($len - 17) 17) -eq ('5A5A' + $mark.Substring(4)) }) "before $cut, now $(Disk $dump $at 8) $(Disk $dump ($len - 17) 17)"
    # 7
    Tab 'dump.bin'; Chord $Ctrl $HomeKey; Chord $Ctrl 0x46; if (-not (WaitFor { ($script:box = Box 'Find and Replace') -ne 0 })) { throw 'no dialog' }
    BoxKeys $box 'not in the dump{ENTER}'; Start-Sleep -Milliseconds 500; BoxKeys $box '{ESC}'; [void](WaitFor { (Box 'Find and Replace') -eq 0 }); $busy = "$(Status)"
    Tab 'copy of new.txt'; Chord $Ctrl $End; Keys 'typed'; Check 'another tab can be edited while a search runs' ((Everything) -ceq "$($numbered)typed") "$busy, then $(State)"; Chord $Ctrl 0x53; [void](WaitFor { (Title) -notmatch '^\*' })
    Tab 'dump.bin'; $busy = WaitFor { "$(Status)" -match 'Search|Working|%' } 1500; Chord @() 0x1B; Check 'the search was still running and can be stopped' ($busy -and (WaitFor { "$(Status)" -match 'Stopped' })) (State)
    Start-Sleep 1; Check 'nothing of it is left in the files' ((Title) -ceq 'dump.bin - Oxied' -and [IO.File]::ReadAllText("$fx\copy of new.txt") -ceq "$($numbered)typed" -and (Disk $dump $at 8) -eq '414243445A5A2D30') (Title)
    $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"; Launch -Keep; Tab 'copy of new.txt'; Check 'and the saved files open again' ((Everything) -ceq "$($numbered)typed" -and ((TabNames) -join '|') -notmatch '\*') ((TabNames) -join '|'); $code = Quit
} catch { Check 'the script ran to its end' $false "$_ at line $($_.InvocationInfo.ScriptLineNumber)"; try { (Picture 'scenario-failed').Dispose() } catch {} }
finally { if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() } }
Remove-Item $fx, $TestData -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "$failures failure(s)"
exit $failures
