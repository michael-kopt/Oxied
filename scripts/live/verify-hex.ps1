# M6: bytes: searching with open places, values at the caret, characters typed
# into the hex view, forms of copies, filling, names, checksums; and the exit
# check in a file of 2 TiB: a part written out, and four bytes patched near its
# end without writing it all.
param([Parameter(Mandatory)][string]$Exe, [string]$Root)
. (Join-Path $PSScriptRoot 'guard.ps1')
if (-not $Root) { $Root = $TestWork }
Assert-TestPath $Root
. (Join-Path $PSScriptRoot 'common.ps1')
Add-Type 'using System; using System.Runtime.InteropServices; public static class Io { [StructLayout(LayoutKind.Sequential)] struct C { public ulong a, b, c, d, written, e; } [DllImport("kernel32.dll")] static extern bool GetProcessIoCounters(IntPtr h, out C c); public static ulong Written(IntPtr h) { C c; GetProcessIoCounters(h, out c); return c.written; } }'
$fx = Join-Path $Root 'hex-fixture'
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue; [void][IO.Directory]::CreateDirectory($fx)
$Ctrl = 0x11; $Shift = 0x10; $HomeKey = 0x24
function State { "'$((Status) -join '|')'" }
function At([long]$offset, [int]$ms = 8000) { WaitFor { (Status)[2] -match ('0x{0:X}\)' -f $offset) } $ms }
function Copied { [Windows.Forms.Clipboard]::Clear(); Menu $args[0]; [void](WaitFor { [Windows.Forms.Clipboard]::ContainsText() } 2000); [Windows.Forms.Clipboard]::GetText() }
function Find { if ((Box 'Find and Replace') -eq 0) { Chord $Ctrl 0x46; if (-not (WaitFor { (Box 'Find and Replace') -ne 0 })) { throw 'no dialog' } }; $script:box = Box 'Find and Replace' }
function Look([string]$what, [string]$keys = '{ENTER}') { Find; BoxKeys $box '%x'; BoxKeys $box ('%f' + ($what -replace '[+^%~(){}\[\]]', '{$0}') + $keys) }
function Row([string]$name) { @(PanelRows $script:values) -match "^$([regex]::Escape($name)) \|" -join '' }
function Shows([string]$name, [string]$want) { WaitFor { (Row $name) -match $want } 4000 }
# A dialog with fields: its title, and the keys.
function Fill([string]$title, [string]$keys) { if (-not (WaitFor { (Box $title) -ne 0 })) { throw "no dialog $title" }; BoxKeys (Box $title) $keys }
try {
    # The exit check. Sparse, so it takes almost no space.
    $huge = "$fx\huge.bin"; [long]$len = 2TB; [IO.File]::WriteAllBytes($huge, [byte[]]@(0)); fsutil sparse setflag $huge | Out-Null
    $f = [IO.File]::Open($huge, 'Open', 'ReadWrite'); $f.SetLength($len)
    $known = [byte[]](1..16); $edge = [long]1TB - 4
    foreach ($at in $edge, ($len - 16)) { $f.Position = $at; $f.Write($known, 0, 16) }; $f.Close()
    Launch $huge; [void](WaitOpened 'huge.bin'); GoTo ($edge - 3000000); [void](At ($edge - 3000000))
    Look '02 03 ?? 05 0? 07'; Check 'bytes with open places are found over the edge of a page' ((At ($edge + 7)) -and (Status)[3] -match '^6 selected \(0x6\)') (State)
    (Picture 'hex-find' $box).Dispose(); (Picture 'hex-found').Dispose()
    BoxKeys $box '{ESC}'; GoTo ($edge + 2000000); [void](At ($edge + 2000000)); Chord $Shift 0x72
    Check 'and backward' (At ($edge + 7)) (State)
    Look 'FE ED' '%l'; [void](WaitFor { (Status)[2] -match 'Searching' } 2000); BoxKeys $box '{ESC}'
    Check 'a list of all in 2 TiB can be stopped' (WaitFor { (Box 'Find and Replace') -eq 0 }) (State)
    GoTo ($len - 16); [void](At ($len - 16)); Chord @() 0x7A; $script:values = PanelOf 'Values'
    Check 'a known value is there in both byte orders' ((Shows '32-bit unsigned' '67305985.*16909060') -and (Row '16-bit signed') -match '513.*258') "$(@(PanelRows $values) -join ' / ')"
    Check 'its place is a file offset' ((Row 'File offset') -match '0x1FFFFFFFFF0') (Row 'File offset'); (Picture 'hex-values' $values).Dispose()
    GoTo ($len - 3); Check 'values that the end of the file cuts off say so' ((Shows '32-bit signed' 'only 3 of 4 bytes') -and (Row '16-bit unsigned') -match '3854.*3599') (Row '32-bit signed')
    Chord @() 0x7A
    Menu 'Tools/Checksums'; [void](WaitFor { (Status)[6] -match 'Summing' }); Chord @() 0x1B
    Check 'checksums of 2 TiB show how far they are, and Esc stops them' (WaitFor { (Status)[2] -match '^Stopped' }) (State)
    # A range over the edge of a page, to a file.
    GoTo ($edge - 1000000); [void](At ($edge - 1000000)); Chord $Ctrl, $Shift 0x42; GoTo ($edge + 1000000); [void](At ($edge + 1000000)); Chord $Ctrl, $Shift 0x42
    [void](WaitFor { (Status)[3] -match 'selected' }); $part = "$fx\part.bin"; Choose 165; TypePath $part
    [void](WaitFor { (Status)[2] -match '^Written' } 15000); $got = if (Test-Path $part) { [IO.File]::ReadAllBytes($part) } else { [byte[]]@() }
    Check 'a selected range is written to a file' ($got.Length -eq 2000000 -and [Convert]::ToHexString($got, 1000000, 16) -eq [Convert]::ToHexString($known) -and @($got -ne 0).Count -eq 16) "$($got.Length) bytes $(State)"
    # Four bytes near the end: cut off in the middle first, then for real.
    function Disk([long]$at, [int]$count) { $f = [IO.File]::Open($huge, 'Open', 'Read', 'ReadWrite, Delete'); $b = [byte[]]::new($count); $f.Position = $at; [void]$f.Read($b); $f.Close(); [Convert]::ToHexString($b) }
    $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"
    $near = $len - 12; Launch $huge -Stage 'patch-writing'; [void](WaitOpened 'huge.bin'); GoTo $edge; [void](At $edge); Keys '99'; GoTo $near; [void](At $near); Keys 'DEADBEEF'
    [void](WaitFor { (Title) -match '^\*' }); Choose 164; Answer 'y'; if (-not $p.WaitForExit(8000)) { throw 'it did not end while patching' }
    Launch -Keep; Check 'a patch that was cut off is asked about' ((Asked) -and (Question) -match 'Some are in the file') "'$(Question)'"; Answer 'n'
    Check 'and the journal puts the old bytes back' (WaitFor { (Disk ($len - 16) 16) -eq '0102030405060708090A0B0C0D0E0F10' -and (Disk $edge 2) -eq '0102' }) (Disk ($len - 16) 16)
    [void](WaitFor { (Title) -match '^\*huge' }); GoTo $near; Check 'the edit is still in the tab' (WaitFor { (BytesAt $near 1) -eq [string][char]0xDE }) (State)
    Chord $Ctrl 0x57; Answer 'n'; $code = Quit; Launch $huge; [void](WaitOpened 'huge.bin'); GoTo $near; [void](At $near); Keys 'DEADBEEF'; [void](WaitFor { (Title) -match '^\*' })
    $before = [Io]::Written($p.Handle); Choose 164; $asked = (Asked) -and ($question = Question) -match '4 bytes'; Answer 'y'
    Check 'the patch is made' ($asked -and (WaitFor { (Title) -eq 'huge.bin - Oxied' } 15000)) "$question $(State)"; $written = [Io]::Written($p.Handle) - $before
    Check 'four bytes are changed, and not their neighbors' ((Disk ($len - 16) 16) -eq '01020304DEADBEEF090A0B0C0D0E0F10' -and (Get-Item $huge).Length -eq $len -and (Disk $edge 16) -eq [Convert]::ToHexString($known)) (Disk ($len - 16) 16)
    Check 'the program wrote no more than a few pages for that' ($written -gt 0 -and $written -lt 1MB) "$written bytes"; Write-Host "INFO $written bytes written, the journal and session included"
    Check 'the journal is gone' (WaitFor { @(Get-ChildItem "$TestData\Oxied\session" -Filter *.patch).Count -eq 0 }) 'still there'
    $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"

    # Editing, in a small file.
    $small = "$fx\small.bin"; [IO.File]::WriteAllBytes($small, [byte[]](0..255)); $extra = "$fx\extra.bin"; [IO.File]::WriteAllBytes($extra, [byte[]](0xAA, 0xBB, 0xCC))
    function Bytes([long]$at, [string]$hex) { WaitFor { $s = BytesAt $at ($hex.Length / 2); ((($s.ToCharArray() | ForEach-Object { '{0:X2}' -f [int]$_ }) -join '') -eq $hex) } }
    Launch $small; [void](WaitOpened 'small.bin'); Chord $Ctrl $HomeKey; Chord @() 0x09; Keys 'Hi'; (Picture 'hex-characters').Dispose()
    Check 'Tab goes to the characters, and typing writes them' (Bytes 0 '48690203') (State)
    Chord @() 0x09; Keys '4a4b'; Check 'and back to the digits' (Bytes 0 '48694A4B04') (State)
    Mouse $hexView 1100 8; Chord $Ctrl $HomeKey; Keys 'Z'; Check 'a click right of the characters goes there, too' (Bytes 0 '5A69') (State)
    Mouse $hexView 150 8; Chord $Ctrl $HomeKey; Keys '41'; Check 'and one on the digits goes back' (Bytes 0 '4169') (State)
    1..4 | ForEach-Object { Chord $Ctrl 0x5A }; [void](WaitFor { (Title) -eq 'small.bin - Oxied' })
    Check 'all of that is undone' ((Bytes 0 '000102') -and (Title) -eq 'small.bin - Oxied') "$(Title) $(State)"
    GoTo '65'; [void](At 65); 1..4 | ForEach-Object { Chord $Shift 0x27 }; $form = 'Edit/Copy Bytes in a Form'
    $forms = @(foreach ($name in 'Hex with Spaces', 'Hex without Spaces', 'Array for Source Text', 'Base64') { Copied "$form/$name" })
    Check 'bytes are copied as text' (($forms -join '|') -match '^41 42 43 44\|41424344\|.*0x41, 0x42, 0x43, 0x44.*\|QUJDRA==$') ($forms -join '|')
    $dump = Copied "$form/Hex Dump"; Check 'and as a dump with offsets' ($dump -match '41.*41 42 43 44.*ABCD') $dump
    foreach ($text in '\x50\x51', '{0x50, 0x51};', $dump) { [Windows.Forms.Clipboard]::SetText($text); GoTo '16'; [void](At 16); Chord $Ctrl 0x56; $want = if ($text -eq $dump) { '41424344' } else { '5051' }; Check "pasted: $($text.Trim())" (Bytes 16 $want) (State); Chord $Ctrl 0x5A; [void](Bytes 16 '10111213') }
    GoTo '32'; [void](At 32); Menu 'Tools/Fill with Bytes…'; if (-not (WaitFor { (Box 'Fill with Bytes') -ne 0 })) { throw 'no dialog' }
    (Picture 'hex-fill' (Box 'Fill with Bytes')).Dispose(); Fill 'Fill with Bytes' '%bDE AD%h0x5{ENTER}'
    Check 'a pattern fills five bytes over the old ones' ((Bytes 32 'DEADDEADDE2526') -and (Status)[1] -match '256') (State); Chord $Ctrl 0x5A
    Chord @() 0x2D; GoTo '32'; [void](At 32); Menu 'Tools/Insert File…'; TypePath $extra
    Check 'a file goes in between' (Bytes 32 'AABBCC2021') (State); Chord $Ctrl 0x5A; Check 'and is undone at once' (Bytes 32 '202122') (State); Chord @() 0x2D
    Look '10 11 12'; [void](At 19); BoxKeys $box '%yFF{TAB}%r'; Check 'another length is refused while bytes are overwritten' (WaitFor { (BoxText $box) -match '3 bytes would become 1' }) (BoxText $box)
    BoxKeys $box '%yF0 F1 F2%r'; Check 'the same length is replaced' (Bytes 16 'F0F1F213') (BoxText $box)
    BoxKeys $box ('%f"ABC"' + '%l'); $list = PanelOf 'Search Results'; Check 'a list shows offsets' (WaitFor { "$(PanelRows $list)" -match '0x41' }) "$(PanelRows $list)"
    BoxKeys $box '{ESC}'; Chord $Ctrl 0x5A

    # Names, and checksums.
    GoTo '100'; [void](At 100); 1..3 | ForEach-Object { Chord $Shift 0x27 }; Chord $Ctrl, $Shift 0x71; Fill 'Name Selection' 'header{ENTER}'
    GoTo '200'; [void](At 200); Chord $Ctrl, $Shift 0x71; Fill 'Name Bookmark' 'the end{ENTER}'
    $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"; Launch -Keep; [void](WaitFor { (Title) -match 'small.bin' })
    Menu 'Search/List of Bookmarks and Ranges'; $marks = PanelOf 'Bookmarks'; Check 'names are there after the next start' (WaitFor { "$(PanelRows $marks)" -match 'header.*100 \(0x64\).*3.*the end.*200' }) "$(PanelRows $marks)"
    (Picture 'hex-marks' $marks).Dispose(); BoxKeys $marks '{HOME}{ENTER}'; Check 'Enter selects the range' (WaitFor { (Status)[3] -match '^3 selected' }) (State)
    [void][W]::Front($marks); BoxKeys $marks '{HOME}{DEL}'; Check 'Del takes it away' (WaitFor { "$(PanelRows $marks)" -notmatch 'header' -and "$(PanelRows $marks)" -match 'the end' }) "$(PanelRows $marks)"
    BoxKeys $marks '{ESC}'; Chord $Ctrl $HomeKey; Menu 'Tools/Checksums'; $sums = PanelOf 'Checksums of'
    $hash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([byte[]](0..255))); $md5 = [Convert]::ToHexString([Security.Cryptography.MD5]::HashData([byte[]](0..255)))
    Check 'checksums are right' (WaitFor { $all = "$(PanelRows $sums)"; $all -match $hash -and $all -match $md5 -and $all -match '29058C73' }) "$(PanelRows $sums)"
    (Picture 'hex-sums' $sums).Dispose(); BoxKeys $sums '{ESC}'
    $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"
} catch { Check 'the script ran to its end' $false "$_ at line $($_.InvocationInfo.ScriptLineNumber)"; try { (Picture 'hex-failed').Dispose() } catch {} }
finally { if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() } }
Remove-Item $fx, $TestData -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "$failures failure(s)"
exit $failures
