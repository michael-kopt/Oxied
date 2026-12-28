# M6: two contents compared by offset: tabs and files, what differs, going
# through it in both tabs, edits that are not saved, and stopping.
param([Parameter(Mandatory)][string]$Exe, [string]$Root)
. (Join-Path $PSScriptRoot 'guard.ps1')
if (-not $Root) { $Root = $TestWork }
Assert-TestPath $Root
. (Join-Path $PSScriptRoot 'common.ps1')
$fx = Join-Path $Root 'compare-fixture'; $huge = "$TestFixtures\huge.bin"
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue; [void][IO.Directory]::CreateDirectory($fx)
if (-not (Test-Path $huge)) { & (Join-Path $PSScriptRoot 'make-fixtures.ps1') }
$Ctrl = 0x11; $Alt = 0x12; $Down = 0x28; $Up = 0x26; $HomeKey = 0x24
function State { "'$((Status) -join '|')'" }
function At([long]$offset) { WaitFor { (Status)[2] -match ('0x{0:X}\)' -f $offset) } }
# Chooses the entry with this number in the menu that asks with what to compare.
function With([int]$entry) { Menu 'Tools/Compare with…'; if (-not (WaitFor { [W]::FindWindowEx(0, 0, '#32768', 0) -ne 0 })) { throw 'no menu' }; [Windows.Forms.SendKeys]::SendWait("{DOWN $entry}{ENTER}"); Start-Sleep -Milliseconds 200 }
$one = "$fx\one.bin"; $two = "$fx\two.bin"; $same = "$fx\same.bin"
$bytes = [byte[]]::new(3MB); [Random]::new(1).NextBytes($bytes); $bytes[0] = 0; [IO.File]::WriteAllBytes($one, $bytes); [IO.File]::WriteAllBytes($same, $bytes)
$other = [byte[]]::new(3MB + 10); $bytes.CopyTo($other, 0); foreach ($at in 100, 1048575, 1048576, 1048577, 2000000) { $other[$at] = $other[$at] -bxor 0xFF }; [IO.File]::WriteAllBytes($two, $other)
try {
    Launch $one, $two; [void](WaitFor { (TabNames).Count -eq 2 }); [void](WaitFor { (Title) -match '(one|two).bin - Oxied' -and "$(Status)" -notmatch 'Opening' }); if ((Title) -match 'two') { Chord $Ctrl 0x09; [void](WaitOpened 'one.bin') }
    With 1; $list = PanelOf 'one.bin and two.bin'
    Check 'the result has the number of ranges and bytes' ((PanelTitle $list) -match '4 differences, 15 bytes') (PanelTitle $list)
    $rows = @(PanelRows $list); Check 'they are listed by offset, also over the edge of a page' ($rows.Count -eq 4 -and $rows[0] -match '^100 \(0x64\).*1 byte' -and $rows[1] -match '0xFFFFF\).*3 bytes' -and $rows[3] -match '0x300000\).*10 bytes, only in two.bin') ($rows -join ' / ')
    (Picture 'compare-list' $list).Dispose(); [void][W]::Front($main); Chord $Ctrl $HomeKey
    Chord $Alt $Down; Check 'Alt+Down selects the first one' ((At 101) -and (Status)[3] -match '^1 selected') (State)
    Chord $Alt $Down; Check 'and the next' ((At 1048578) -and (Status)[3] -match '^3 selected') (State); (Picture 'compare-tab').Dispose()
    Chord $Ctrl 0x09; Check 'the other tab is at the same place' ((WaitFor { (Title) -match 'two.bin' }) -and (At 1048578)) (State)
    Chord $Alt $Down; Chord $Alt $Down; Check 'the last is what only one has' ((At (3MB + 10)) -and (Status)[3] -match '^10 selected') (State)
    Chord $Alt $Down; Check 'after it the first, which is told' ((WaitFor { "$(Status)" -match 'Went on at the start' }) -and (Status)[3] -match '^1 selected') (State)
    Chord $Alt $Up; Check 'and back' (WaitFor { (Status)[3] -match '^10 selected' }) (State)
    BoxKeys $list '{HOME}{DOWN}{DOWN}{ENTER}'; Check 'a row of the list goes there' ((At 2000001) -and (Title) -match 'two.bin') (State)
    # An edit that is not saved counts; the difference goes away with it.
    if (-not (WaitFor { [W]::Front($main) })) { throw 'not in front' }; GoTo '100'; [void](At 100); Keys ('{0:X2}' -f $bytes[100]); [void](WaitFor { (Title) -match '^\*two' })
    With 1; Check 'what is not saved is compared, too' (WaitFor { (PanelTitle $list) -match '^\*?two.bin and one.bin: 3 differences' }) (PanelTitle $list)
    [void][W]::Front($main); Chord $Ctrl 0x5A; [void](WaitFor { (Title) -eq 'two.bin - Oxied' }); Chord $Ctrl $HomeKey; Chord $Alt $Down
    Check 'an edit after that is told' (WaitFor { "$(Status)" -match 'compare again' }) (State)
    Chord $Ctrl 0x09; [void](WaitFor { (Title) -match 'one.bin' }); With 2; TypePath $same
    Check 'a file that is not open is the same' (WaitFor { (PanelTitle $list) -match 'one.bin and same.bin: the same 3,?.?145,?.?728 bytes' }) (PanelTitle $list)
    $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"

    Launch '--no-session', $huge; [void](WaitOpened 'huge.bin'); Menu 'Tools/Compare with…'; TypePath $huge
    Check 'comparing 2 TiB shows how far it is' (WaitFor { "$(Status)" -match 'Comparing \d+ %' }) (State)
    GoTo '4096'; Check 'the file can be used meanwhile' ((At 4096) -and "$(Status)" -match 'Comparing') (State)
    Chord @() 0x1B; Check 'and Esc stops it' (WaitFor { "$(Status)" -match 'Stopped' -and "$(Status)" -notmatch 'Comparing' }) (State)
    Menu 'Tools/Checksums'; [void](WaitFor { "$(Status)" -match 'Summing' }); $code = Quit; Check 'it closes cleanly while it works' ($code -eq 0) "exit=$code"
} catch { Check 'the script ran to its end' $false "$_ at line $($_.InvocationInfo.ScriptLineNumber)"; try { (Picture 'compare-failed').Dispose() } catch {} }
finally { if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() } }
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "$failures failure(s)"
exit $failures
