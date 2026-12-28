# M5: Find and Replace, also over the edges of pages, in tabs and selections.
param([Parameter(Mandatory)][string]$Exe, [string]$Root)
. (Join-Path $PSScriptRoot 'guard.ps1')
if (-not $Root) { $Root = $TestWork }
Assert-TestPath $Root
. (Join-Path $PSScriptRoot 'common.ps1')
$fx = Join-Path $Root 'search-fixture'; $nl = "`r`n"
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue; [void][IO.Directory]::CreateDirectory($fx)
$Ctrl = 0x11; $Shift = 0x10; $Alt = 0x12; $End = 0x23; $HomeKey = 0x24; $Left = 0x25; $Up = 0x26; $Right = 0x27; $Down = 0x28
function Bytes([string]$path) { [Convert]::ToHexString([IO.File]::ReadAllBytes($path)) }
function Hex([string]$text) { [Convert]::ToHexString([Text.Encoding]::UTF8.GetBytes($text)) }
function Line { "'$((Status) -join '|')' '$($script:seen -replace "`r", '<' -replace "`n", '>' -replace "`t", '~')'" }
function Save { Chord $Ctrl 0x53; [void](WaitFor { (Title) -notmatch '^\*' -and (Status)[6] -eq '' }) }
function Copied { [Windows.Forms.Clipboard]::Clear(); Chord $Ctrl 0x43; [void](WaitFor { [Windows.Forms.Clipboard]::ContainsText() } 2000); [Windows.Forms.Clipboard]::GetText() }
$big = "$fx\big.txt"; $small = "$fx\small.txt"; $other = "$fx\other.txt"; $needle = 'NEEDLE12'
$bytes = [Text.Encoding]::ASCII.GetBytes("abcdefg`n" * 524288); $places = 65533, 1048573, 3145725
foreach ($at in $places) { [Text.Encoding]::ASCII.GetBytes($needle).CopyTo($bytes, $at) }; [IO.File]::WriteAllBytes($big, $bytes)
$before = "one 1`r`nTwo 22`r`none two`r`nstone"; [IO.File]::WriteAllText($small, $before); [IO.File]::WriteAllText($other, 'one more')
function Find { if ((Box 'Find and Replace') -eq 0) { Chord $Ctrl 0x46; if (-not (WaitFor { (Box 'Find and Replace') -ne 0 })) { throw 'no dialog' } }; $script:box = Box 'Find and Replace' }
function Says([string]$want, [int]$ms = 5000) { WaitFor { (BoxText $script:box) -match $want } $ms }
# In the dialog: what is looked for, and then more keys.
function Look([string]$what, [string]$keys) { Find; BoxKeys $box ('%f' + ($what -replace '[+^%~(){}\[\]]', '{$0}') + $keys) }
function At([long]$offset) { WaitFor { (Status)[2] -match ('0x{0:X}\)' -f $offset) -or (Status)[2] -match ('0x{0:X}\)' -f ($offset + 8)) } }
try {
    Launch $big; [void](WaitOpened 'big.txt'); Chord $Ctrl $HomeKey
    Look $needle '{ENTER}'; Check 'a match over the edge of a page is found' ((At $places[0]) -and (Selected $textView) -ceq $needle) (Line)
    BoxKeys $box '{F3}'; Check 'also with F3 in the dialog' ((At $places[1]) -and (Selected $textView) -ceq $needle) (Line)
    BoxKeys $box '{ESC}'; Check 'Escape closes it' (WaitFor { (Box 'Find and Replace') -eq 0 }) 'still there'
    Chord @() 0x72; Check 'F3 goes on in the file' ((At $places[2]) -and (Selected $textView) -ceq $needle) (Line); (Picture 'search-found').Dispose()
    Chord @() 0x72; Check 'and starts again at the end' (WaitFor { (Status)[2] -eq 'Went on at the start' }) (Line)
    Chord @() 0x72; Check 'from its first match' (At $places[1]) (Line)
    Chord $Shift 0x72; Check 'Shift+F3 goes the other way' (At $places[0]) (Line)
    Chord $Shift 0x72; Check 'also over the start' (WaitFor { (Status)[2] -eq 'Went on at the end' }) (Line)
    Find; BoxKeys $box '%o'; Check 'matches are counted' (Says '3 matches') (BoxText $box)
    BoxKeys $box '%l'; Check 'and listed' (WaitFor { (Box 'Search Results: 3 matches' 'OxiedPanel') -ne 0 }) (BoxText $box); (Picture 'search-dialog' $box).Dispose()
    $list = Box 'Search Results: 3 matches' 'OxiedPanel'; (Picture 'search-listed' $list).Dispose(); BoxKeys $box '{ESC}'; BoxKeys $list '{DOWN}{ENTER}'; Check 'a result leads to its place' (At $places[1]) (Line)
    Look 'nothing like this' '{ENTER}'; Check 'none is told' (WaitFor { "$(Status)" -match 'No match|not found' }) (Line)
    $p.Refresh(); $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"

    Launch $other, $small; [void](WaitOpened 'small.txt'); Chord $Ctrl $HomeKey
    Look 'ONE' '%o'; Check 'case does not count at first' (Says '3 matches') (BoxText $box)
    BoxKeys $box '%c%o'; Check 'but can' (Says 'No match') (BoxText $box)
    BoxKeys $box '%c%w%o'; Check 'only whole words' (Says '2 matches') (BoxText $box); BoxKeys $box '%w'
    Look '1\r\nT' '%e%o'; Check 'escapes find line endings' (Says '1 match') (BoxText $box)
    Look '(' '%g%o'; Check 'a wrong expression is told' (WaitFor { (BoxText $box) -match 'unclosed|expression|parenthes' }) (BoxText $box)
    Look '(\w+) (\d+)' '%y$2-$1%a'; Check 'the number is asked before all are replaced' ((Asked) -and (Question) -match 'Replace 2 matches in small.txt') "'$(Question)'"; Answer 'n'
    Check 'No changes nothing' ((Title) -eq 'small.txt - Oxied') (Title)
    BoxKeys $box '%a'; Answer 'y'; Check 'Yes replaces with the groups' (Has "1-one`r`n22-Two`r`none two`r`nstone") (Line)
    Chord $Ctrl 0x5A; Check 'in one step' ((WaitFor { (Title) -notmatch '^\*' }) -and (Has $before)) (Line)
    BoxKeys $box '{ESC}'; Chord $Ctrl $HomeKey; Chord @() $Down; Chord @() $Down; Chord $Shift $End; Menu 'Selection/On Selection/Search in Selection…'; [void](WaitFor { (Box 'Find and Replace') -ne 0 })
    Look 'one' '%t%y1%a'; Check 'a selection limits it' ((Asked) -and (WaitFor { (Question) -match 'Replace 1 match ' })) "'$(Question)'"; Answer 'y'
    Check 'and only that is replaced' (Has "one 1`r`nTwo 22`r`n1 two`r`nstone") (Line); Chord $Ctrl 0x5A
    Look 'one' '%b%a'; Check 'all tabs are searched' ((Asked) -and (Question) -match 'Replace 4 matches in 2 tabs') "'$(Question)'"; Answer 'y'
    Check 'and replaced' ((Has "1 1`r`nTwo 22`r`n1 two`r`nst1") -and (WaitFor { "$(TabNames)" -match '\*other.txt' })) "$(TabNames) $(Line)"
    Chord $Ctrl 0x5A; Chord $Ctrl 0x09; [void](WaitFor { (Title) -match 'other' }); Chord $Ctrl 0x5A; [void](WaitFor { (Title) -notmatch '^\*' }); Chord $Ctrl 0x09; [void](WaitFor { (Title) -match 'small' })
    Look 'one' '%d'; Chord $Ctrl $HomeKey; BoxKeys $box '{ENTER}%r'; Check 'one is replaced, and the next one found' ((Has "1 1`r`nTwo 22`r`none two`r`nstone")) (Line); Chord $Ctrl 0x5A
    Look 'abc' '^a^c'; Check 'the fields have their own shortcuts' (WaitFor { [Windows.Forms.Clipboard]::GetText() -eq 'abc' }) ([Windows.Forms.Clipboard]::GetText()); BoxKeys $box '{ESC}'
    Chord $Ctrl $HomeKey; Chord @() $Down; Chord $Ctrl 0x71; Chord $Ctrl $End; Chord @() 0x71
    Check 'a bookmark is found again' (WaitFor { (AtCaret $textView 'Line') -match '^Two' }) (AtCaret $textView 'Line'); (Picture 'search-bookmark').Dispose()
    Chord $Ctrl $HomeKey; Chord $Ctrl 0x72; Check 'the word at the caret is found' (WaitFor { (AtCaret $textView 'Line') -match '^one two' }) (Line)
    Check 'the files are as they were' ((Bytes $small) -eq (Hex $before) -and (Title) -eq 'small.txt - Oxied') (Title)
    $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"

    # Many matches in a large file, and one search that has to be stopped.
    $many = "$fx\many.txt"; $part = [Text.Encoding]::ASCII.GetBytes((('x' * 57) + " cat`r`n") * 65536); $f = [IO.File]::Create($many); foreach ($i in 1..64) { $f.Write($part) }; $f.Close()
    $hash = (Get-FileHash $many).Hash; $length = [IO.FileInfo]::new($many).Length
    Launch $many; [void](WaitOpened 'many.txt'); Look 'cat' ''; $sw = [Diagnostics.Stopwatch]::StartNew(); BoxKeys $box '%o'
    $done = Says '4,194,304 matches' 60000; $count = $sw.ElapsedMilliseconds; Check 'four million matches are counted' $done (BoxText $box)
    $sw.Restart(); BoxKeys $box '%ybird%a'; $asked = Asked 60000; $look = $sw.ElapsedMilliseconds; Check 'and shown before they are replaced' ($asked -and (WaitFor { (Question) -match 'Replace 4,194,304 matches' })) "'$(Question)'"
    Answer 'y'; Check 'then replaced' (WaitFor { (Status)[1] -match ('^{0:N0} bytes' -f ($length + 4194304)) } 10000) (Line)
    $p.Refresh(); Write-Host "INFO $([Math]::Round($length / 1MB)) MB: counted in $count ms, replacements made in $look ms, $([Math]::Round($p.PrivateMemorySize64 / 1MB)) MB of memory"
    Chord $Ctrl 0x5A; Check 'and undone at once' ((WaitFor { (Title) -eq 'many.txt - Oxied' }) -and (Get-FileHash $many).Hash -eq $hash) (Title)
    $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"
    Launch '--no-session', "$TestFixtures\huge.bin"; [void](WaitOpened 'huge.bin'); Look 'not there' '{ENTER}{ESC}'
    Check 'a search of terabytes shows how far it is' (WaitFor { "$(Status)" -match 'Working' }) (Line)
    Chord @() 0x1B; Check 'and Escape stops it, which is told' (WaitFor { "$(Status)" -match 'Stopped' -and "$(Status)" -notmatch 'Working' }) (Line)
    $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"
} catch { Check 'the script ran to its end' $false "$_ at line $($_.InvocationInfo.ScriptLineNumber)"; try { (Picture "$([IO.Path]::GetFileNameWithoutExtension($PSCommandPath))-failed").Dispose() } catch {} }
finally { if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() } }
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "$failures failure(s)"
exit $failures
