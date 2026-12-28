# M5: the Edit menu, with the keyboard only. Each row is done, compared and undone.
param([Parameter(Mandatory)][string]$Exe, [string]$Root)
. (Join-Path $PSScriptRoot 'guard.ps1')
if (-not $Root) { $Root = $TestWork }
Assert-TestPath $Root
. (Join-Path $PSScriptRoot 'common.ps1')
$fx = Join-Path $Root 'text-fixture'; $nl = "`r`n"
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue; [void][IO.Directory]::CreateDirectory($fx)
$Ctrl = 0x11; $Shift = 0x10; $Alt = 0x12; $End = 0x23; $HomeKey = 0x24; $Left = 0x25; $Up = 0x26; $Right = 0x27; $Down = 0x28
function Bytes([string]$path) { [Convert]::ToHexString([IO.File]::ReadAllBytes($path)) }
function Hex([string]$text) { [Convert]::ToHexString([Text.Encoding]::UTF8.GetBytes($text)) }
function Line { "'$((Status) -join '|')' '$($script:seen -replace "`r", '<' -replace "`n", '>' -replace "`t", '~')'" }
function Save { Chord $Ctrl 0x53; [void](WaitFor { (Title) -notmatch '^\*' -and (Status)[6] -eq '' }) }
function Copied { [Windows.Forms.Clipboard]::Clear(); Chord $Ctrl 0x43; [void](WaitFor { [Windows.Forms.Clipboard]::ContainsText() } 2000); [Windows.Forms.Clipboard]::GetText() }
$lines = 'beta Two', 'alpha one', '', 'beta Two', '10', '9'; $text = "$fx\text.ps1"; [IO.File]::WriteAllText($text, $lines -join $nl)
$blanks = "$fx\blanks.txt"; [IO.File]::WriteAllText($blanks, "  a b  `r`n`tb`t`r`n `r`nend")
$links = "$fx\links.txt"; [IO.File]::WriteAllText($links, "other.txt`r`nftp://example.org`r`nmissing.txt"); [IO.File]::WriteAllText("$fx\other.txt", 'other')
# From the start of the file: selects, acts, compares, and undoes it.
function Row([string]$name, [scriptblock]$select, [scriptblock]$act, [string[]]$want) {
    Chord $Ctrl $HomeKey; if ($select) { & $select }; & $act
    Check $name (Has ($want -join $nl)) (Line)
    Chord $Ctrl 0x5A; if (-not (WaitFor { (Title) -notmatch '^\*' })) { Check "$name, undone" $false (Title) }
}
$first = { Chord $Shift $End }; $two = { Chord $Shift $Down; Chord $Shift $End }; $rest = $lines[1..5]
try {
    Launch $text; [void](WaitOpened 'text.ps1')
    Row 'uppercase' $first { Chord $Ctrl, $Shift 0x55 } (, 'BETA TWO' + $rest)
    Row 'lowercase' $first { Chord $Ctrl 0x55 } (, 'beta two' + $rest)
    Row 'title case' $first { Chord $Alt 0x55 } (, 'Beta Two' + $rest)
    Row 'sentence case' $first { Chord $Ctrl, $Alt 0x55 } (, 'Beta two' + $rest)
    Row 'inverted case' $first { Menu 'Text/Convert Case to/iNVERT cASE' } (, 'BETA tWO' + $rest)
    Row 'a line is duplicated' $null { Chord $Ctrl 0x44 } (, 'beta Two' + $lines)
    Row 'and deleted' $null { Chord $Ctrl, $Shift 0x4C } $rest
    Row 'moved down' $null { Chord $Ctrl, $Shift $Down } ('alpha one', 'beta Two' + $lines[2..5])
    Row 'and up' { Chord @() $Down } { Chord $Ctrl, $Shift $Up } ('alpha one', 'beta Two' + $lines[2..5])
    Row 'an empty line comes above' $null { Chord $Ctrl, $Alt 0x0D } (, '' + $lines)
    Row 'or below' $null { Chord $Ctrl, $Alt, $Shift 0x0D } ('beta Two', '' + $rest)
    Row 'lines are joined' $two { Chord $Ctrl 0x4A } (, 'beta Two alpha one' + $lines[2..5])
    Row 'and split' $first { Chord $Ctrl 0x49; if (-not (Asked)) { throw 'no dialog to split' }; Start-Sleep -Milliseconds 200; [Windows.Forms.SendKeys]::SendWait('%c4{ENTER}') } ('beta', 'Two' + $rest)
    Row 'sorted' $null { Menu 'Text/Line Operations/Sort Lines Lexicographically Ascending' } ('', '10', '9', 'alpha one', 'beta Two', 'beta Two')
    Row 'as numbers, the largest first' $null { Menu 'Text/Line Operations/Sort Lines as Integers Descending' } ('10', '9', 'beta Two', 'beta Two', 'alpha one', '')
    Row 'reversed' $null { Menu 'Text/Line Operations/Reverse Line Order' } ($lines[5..0])
    Row 'without duplicates' $null { Menu 'Text/Line Operations/Remove Duplicate Lines' } ($lines[0..2] + $lines[4..5])
    Row 'without empty lines' $null { Menu 'Text/Line Operations/Remove Empty Lines' } ($lines[0..1] + $lines[3..5])
    Row 'a comment is toggled' $null { Chord $Ctrl 0x51 } (, '# beta Two' + $rest)
    Row 'on two lines' $two { Chord $Ctrl 0x4B } ('# beta Two', '# alpha one' + $lines[2..5])
    Row 'a block comment' $first { Chord $Ctrl, $Shift 0x51 } (, '<#beta Two#>' + $rest)
    Row 'Tab indents whole lines' $two { Chord @() 0x09 } ("`tbeta Two", "`talpha one" + $lines[2..5])
    Chord $Ctrl $HomeKey; & $two; Chord @() 0x09; Chord $Shift 0x09
    Check 'and Shift+Tab takes it back' (Has ($lines -join $nl)) (Line)
    Chord $Ctrl 0x5A; Chord $Ctrl 0x5A; [void](WaitFor { (Title) -notmatch '^\*' })
    Chord $Ctrl $HomeKey; Menu 'Edit/Insert/Date and Time (ISO 8601)'; [void](WaitFor { (Title) -match '^\*' })
    Check 'the date is inserted' ((Everything) -match "^$(Get-Date -Format 'yyyy-MM-dd')T\d\d:\d\d:\d\dbeta Two") (Line)
    Chord $Ctrl 0x5A
    Chord $Ctrl $HomeKey; Menu 'Edit/Insert/Date and Time (Short)'; [void](WaitFor { (Title) -match '^\*' })
    Check 'also in the way of the region' ((Everything) -match '^\d.*\d ?\S* .*\dbeta Two') (Line); Chord $Ctrl 0x5A
    foreach ($row in @('Full File Path', $text), @('Filename', 'text.ps1'), @('Directory Path', $fx)) {
        [Windows.Forms.Clipboard]::Clear(); Menu "Edit/Copy to Clipboard/$($row[0])"
        Check "copied: $($row[0])" (WaitFor { [Windows.Forms.Clipboard]::GetText() -eq $row[1] }) ([Windows.Forms.Clipboard]::GetText())
    }
    Chord $Ctrl $HomeKey; Chord $Ctrl, $Shift 0x42; Chord $Ctrl $Right; Chord @() $End; Chord $Ctrl, $Shift 0x42; $got = Copied
    Check 'a selection is begun and ended' ($got -ceq 'beta Two') "'$got'"
    foreach ($row in @('Plain Text', 'a b', 'a b'), @('Bytes Written as Hex', '41 42', 'AB'), @('Bytes Written as Base64', 'aGk=', 'hi')) {
        Row "pasted: $($row[0])" $null { [Windows.Forms.Clipboard]::SetText($row[1]); Menu "Edit/Paste Special/$($row[0])" } (, "$($row[2])beta Two" + $rest)
    }
    Row 'pasted: as a column' $null { [Windows.Forms.Clipboard]::SetText("1`r`n2"); Menu 'Edit/Paste Special/As a Column' } ('1beta Two', '2alpha one' + $lines[2..5])
    Chord $Ctrl $HomeKey; [Windows.Forms.Clipboard]::SetText('xyz'); Menu 'Edit/Paste Special/Bytes Written as Hex'
    Check 'what is no hex is refused' ((WaitFor { (Status)[2] -match 'is no hex' }) -and (Title) -notmatch '^\*') (Line)
    Chord $Ctrl $End; Chord @() 0x0D; Keys 'alp'; Chord $Ctrl 0x0D
    Check 'a word is completed' (Has (($lines + 'alpha') -join $nl)) (Line)
    foreach ($i in 1..4) { if ((Title) -match '^\*') { Chord $Ctrl 0x5A } }
    Menu 'Text/Character Panel'; $box = Box 'Characters' 'OxiedPanel'; BoxKeys $box '{DOWN}{DOWN}{ENTER}'; (Picture 'text-characters' $box).Dispose(); Chord $Ctrl $HomeKey
    Check 'a character comes from its panel' ((Title) -match '^\*' -and (Everything) -match '"') (Line); BoxKeys $box '{ESC}'
    foreach ($i in 1..4) { if ((Title) -match '^\*') { Chord $Ctrl 0x5A } }
    Chord $Ctrl $HomeKey; Chord $Shift $End; [void](Copied); Chord @() $Down; Chord @() $HomeKey; Chord $Shift $End; [void](Copied); Chord $Ctrl $HomeKey
    Menu 'Edit/Clipboard History'; $box = Box 'Clipboard History' 'OxiedPanel'; BoxKeys $box '{DOWN}{ENTER}'
    Check 'an older copy comes from the history' (Has ((, 'beta Twobeta Two' + $rest) -join $nl)) (Line); BoxKeys $box '{ESC}'; Chord $Ctrl 0x5A
    Menu 'Settings/Keep Clipboard History'; Menu 'Edit/Clipboard History'
    Check 'which can be off' ((Asked) -and (Question) -match 'history is off') 'no message'; Dismiss 0x0D; Menu 'Settings/Keep Clipboard History'
    Menu 'Edit/Read-Only'; Check 'a tab can be locked' (WaitFor { (Status)[7] -eq 'Locked' }) (Line)
    Chord $Ctrl $HomeKey; Keys 'x'; Chord $Ctrl 0x44; Check 'then nothing changes it' ((Title) -eq 'text.ps1 - Oxied' -and (Has ($lines -join $nl))) (Line)
    Menu 'Edit/Read-Only'; Chord $Ctrl $HomeKey; Keys 'x'; Check 'until it is unlocked' (WaitFor { (Title) -match '^\*' }) (Line); Chord $Ctrl 0x5A
    Menu 'Language/JSON'; Chord $Ctrl 0x51; Check 'a format without comments gets none' ((WaitFor { (Status)[2] -match 'JSON has no line comments' }) -and (Title) -notmatch '^\*') (Line)
    Check 'after all that the file is as it was' ((Has ($lines -join $nl)) -and (Bytes $text) -eq (Hex ($lines -join $nl))) (Line)
    $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"

    Launch $blanks; [void](WaitOpened 'blanks.txt'); $b = 'Text/Blank Operations'
    Row 'blanks go at the end' $null { Menu "$b/Trim Trailing Space" } ('  a b', "`tb", '', 'end')
    Row 'and on both sides' $null { Menu "$b/Trim Leading and Trailing Space" } ('a b', 'b', '', 'end')
    Row 'line ends become spaces' $null { Menu "$b/EOL to Space" } "  a b   `tb`t   end"
    Row 'tabs become spaces' $null { Menu "$b/TAB to Space" } ('  a b  ', '    b   ', ' ', 'end')
    Row 'lines with only blanks go' $null { Menu 'Text/Line Operations/Remove Empty Lines with Blanks' } ('  a b  ', "`tb`t", 'end')
    Menu 'Settings/Tab Width/8'; Row 'the width of tabs can be set' $null { Menu "$b/TAB to Space" } ('  a b  ', '        b       ', ' ', 'end')
    $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"

    Launch $links; [void](WaitOpened 'links.txt'); Chord $Ctrl $HomeKey; Chord @() $Down; Chord $Shift $End; Menu 'Selection/On Selection/Open Link'
    Check 'only links to the web are opened' (WaitFor { (Status)[2] -match 'Select a link' }) (Line)
    Chord $Ctrl $End; Chord $Shift $HomeKey; Menu 'Selection/On Selection/Open File'
    Check 'a missing file is told' (WaitFor { (Status)[2] -match 'There is no file' }) (Line)
    Chord $Ctrl $HomeKey; Chord $Shift $End; Menu 'Selection/On Selection/Open File'
    Check 'a selected name is opened' (WaitOpened 'other.txt') (Title)
    Menu 'Settings/Indent with Spaces'; [void](WaitFor { Get-ChildItem $TestData -Recurse -Filter ox.ini })
    $code = Quit
    $ini = @(Get-ChildItem $TestData -Recurse -Filter ox.ini)[0].FullName; Add-Content $ini "key.reverse_lines=Ctrl+Alt+R`nkey.duplicate_line="
    Launch -Keep '--no-session', $links; [void](WaitOpened 'links.txt')
    Row 'a shortcut can be changed' $null { Chord $Ctrl, $Alt 0x52 } ('missing.txt', 'ftp://example.org', 'other.txt')
    $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"
} catch { Check 'the script ran to its end' $false "$_ at line $($_.InvocationInfo.ScriptLineNumber)"; try { (Picture "$([IO.Path]::GetFileNameWithoutExtension($PSCommandPath))-failed").Dispose() } catch {} }
finally { if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() } }
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "$failures failure(s)"
exit $failures
