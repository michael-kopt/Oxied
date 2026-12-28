# M2: edits in a file of 2 TiB, at its start and near its end, seen in both
# views and undone; half bytes, INS and OVR, and what is asked before edits
# are lost. The file itself must stay as it is.
param([Parameter(Mandatory)][string]$Exe, [string]$Root)
. (Join-Path $PSScriptRoot 'guard.ps1')
if (-not $Root) { $Root = $TestWork }
Assert-TestPath $Root
. (Join-Path $PSScriptRoot 'common.ps1')
$huge = "$TestFixtures\huge.bin"; $fx = Join-Path $Root 'edit-fixture'
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue; [void][IO.Directory]::CreateDirectory($fx)
if (-not (Test-Path $huge)) { & (Join-Path $PSScriptRoot 'make-fixtures.ps1') }
$stamp = (Get-Item $huge).LastWriteTimeUtc; $length = (Get-Item $huge).Length
$small = "$fx\small.bin"; [IO.File]::WriteAllBytes($small, [byte[]](0..63))
function Length { (Status)[1] }
try {
    Launch '--no-session', $huge
    [void](WaitOpened 'huge.bin'); $before = Length
    Chord 0x11 0x24; $first = BytesAt 0 8
    Check 'a binary file starts in overwrite mode' ((Status)[7] -eq 'OVR') "status='$((Status) -join '|')'"
    Chord @() 0x2D
    Check 'Insert changes to insert mode' (WaitFor { (Status)[7] -eq 'INS' }) "status='$((Status) -join '|')'"
    Keys '4f'
    Check 'a byte is inserted at the start' (WaitFor { (BytesAt 0 9) -eq "O$first" }) "'$(BytesAt 0 9)'"
    Check 'the file is one byte longer' ((Length) -ne $before) "'$(Length)'"
    Check 'the title has a mark' (WaitFor { (Title) -eq '*huge.bin - Oxied' -and (TabNames)[0] -eq '*huge.bin' }) "'$(Title)' '$((TabNames)[0])'"
    Chord @() 0x2D
    $near = $length - 100; GoTo $near; [void](WaitFor { (Status)[2] -match ('0x{0:X}\)' -f $near) })
    $old = BytesAt $near 2; Keys '4b4a'
    Check 'two bytes near the end are overwritten' (WaitFor { (BytesAt $near 2) -eq 'KJ' }) "'$(BytesAt $near 2)'"
    Chord @() 0x78
    Check 'the text view shows them, too' (WaitFor { (ViewText $textView) -match 'KJ' }) "'$(((ViewText $textView) -split "`n")[0])'"
    (Picture 'edit-huge').Dispose()
    $p.Refresh(); $memory = $p.PrivateMemorySize64 / 1MB; Check 'that takes little memory' ($memory -lt 300) "$memory MB"
    Chord @() 0x77
    Chord 0x11 0x5A
    Check 'undo brings the old bytes back' (WaitFor { (BytesAt $near 2) -eq $old }) "'$(BytesAt $near 2)'"
    Chord 0x11 0x5A
    Check 'and again the length' (WaitFor { (Length) -eq $before -and (BytesAt 0 8) -eq $first }) "'$(Length)' '$(BytesAt 0 8)'"
    Check 'nothing is left to save' (WaitFor { (Title) -eq 'huge.bin - Oxied' }) "'$(Title)'"
    Chord 0x11 0x59
    Check 'redo inserts it again' (WaitFor { (BytesAt 0 9) -eq "O$first" }) "'$(BytesAt 0 9)'"
    [void][W]::PostMessage($main, 0x10, 0, 0)
    Check 'closing asks before changes are lost' (Asked) 'not asked'
    Answer 'n'
    Check 'and No keeps them' ((Title) -eq '*huge.bin - Oxied') "'$(Title)'"
    Chord 0x11 0x5A; [void](WaitFor { (Title) -eq 'huge.bin - Oxied' })
    $code = Quit; Check 'without changes it closes at once' ($code -eq 0) "exit=$code"
    $now = Get-Item $huge; Check 'the file is as it was' ($now.Length -eq $length -and $now.LastWriteTimeUtc -eq $stamp) "$($now.Length) $($now.LastWriteTimeUtc)"

    Launch '--no-session', $small
    [void](WaitOpened 'small.bin'); Chord 0x11 0x24
    Keys 'a'
    Check 'one digit is not a byte yet' ((WaitFor { (Status)[2] -match 'typing A_' }) -and (Title) -eq 'small.bin - Oxied') "status='$((Status) -join '|')'"
    (Picture 'edit-half').Dispose()
    Chord @() 0x1B
    Check 'Escape drops it' (WaitFor { (Status)[2] -notmatch 'typing' }) "status='$((Status) -join '|')'"
    Chord @() 0x2E
    Check 'Delete needs insert mode' (WaitFor { (Status)[2] -match 'Insert' }) "status='$((Status) -join '|')'"
    Keys 'c'; Keys '3'; Chord 0x10 0x27; Chord 0x10 0x27; Chord 0x11 0x43
    Check 'copying gives digits' (([Windows.Forms.Clipboard]::GetText()) -eq '01 02') "'$([Windows.Forms.Clipboard]::GetText())'"
    Chord 0x11 0x23; Chord 0x11 0x56
    Check 'pasting past the end is refused in overwrite mode' ((WaitFor { (Status)[2] -match 'Too long' }) -and (Length) -match '^64 ') "status='$((Status) -join '|')'"
    Chord @() 0x2D; Chord 0x11 0x56
    Check 'and works in insert mode' (WaitFor { (Length) -match '^66 ' }) "status='$((Status) -join '|')'"
    $wanted = 'C3 ' + (((1..63) + 1, 2 | ForEach-Object { '{0:X2}' -f $_ }) -join ' ')
    $all = Everything; Check 'all bytes are what they should be' ($all -eq $wanted) "'$all'"
    Chord 0x11 0x57; Answer 'n'
    Check 'a tab closes when its changes may go' (WaitFor { (Title) -eq 'Oxied' }) "'$(Title)'"
    $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"
} catch { Check 'the script ran to its end' $false "$_ at line $($_.InvocationInfo.ScriptLineNumber)" }
finally { if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() } }
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "$failures failure(s)"
exit $failures
