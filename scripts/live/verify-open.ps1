# M0: files open from the command line and by dropping them, each in its tab.
param([Parameter(Mandatory)][string]$Exe, [string]$Root)
. (Join-Path $PSScriptRoot 'guard.ps1')
if (-not $Root) { $Root = $TestWork }
Assert-TestPath $Root
. (Join-Path $PSScriptRoot 'common.ps1')
$fx = Join-Path $Root 'open-fixture'; Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue
[void][IO.Directory]::CreateDirectory("$fx\folder")
$text = "$fx\Grüße & notes.txt"; $data = "$fx\data.bin"; $empty = "$fx\empty.txt"
[IO.File]::WriteAllText($text, "name = `"Oxied`"`r`n" * 200)
[IO.File]::WriteAllBytes($data, [byte[]](0..255 * 16))
[IO.File]::WriteAllBytes($empty, [byte[]]::new(0))
$hashes = { (Get-ChildItem $fx -File | ForEach-Object { (Get-FileHash $_).Hash + $_.LastWriteTimeUtc.Ticks }) -join ' ' }
$before = & $hashes
try {
    $identity = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
    Write-Host "INFO administrator: $($identity.IsInRole('Administrator'))"

    Launch
    Check 'without a file it says it is ready' (WaitFor { (Status)[0] -eq 'Ready' }) "status='$(Status)'"
    Check 'and has no tab' ((TabNames).Count -eq 0 -and (Title) -eq 'Oxied') "tabs='$(TabNames)' title='$(Title)'"
    $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"

    Launch $text, $data
    Check 'two paths make two tabs' (WaitFor { (TabNames).Count -eq 2 }) "tabs='$(TabNames)'"
    Check 'the last one is shown' ((WaitOpened 'data.bin') -and (ActiveTab) -eq 'data.bin') "title='$(Title)' active='$(ActiveTab)'"
    Check 'with its path and exact length' ((Status)[0] -eq $data -and (Status)[1] -eq '4,096 bytes (0x1000)') "status='$((Status) -join '|')'"
    $image = Picture 'open-data'
    $colors = [Collections.Generic.HashSet[int]]::new()
    for ($y = [int]($image.Height / 4); $y -lt $image.Height / 2; $y += 2) { for ($x = 10; $x -lt $image.Width / 2; $x++) { [void]$colors.Add($image.GetPixel($x, $y).ToArgb()) } }
    Check 'the editor area shows text' ($colors.Count -gt 8) "$($colors.Count) colors"

    Chord 0x11 0x09
    Check 'Ctrl+Tab goes to the other tab, with its name in full' ((WaitOpened 'Grüße & notes.txt') -and (ActiveTab) -match '^Grüße &&? notes\.txt$') "title='$(Title)' active='$(ActiveTab)'"
    Chord 0x11, 0x10 0x09
    Check 'Ctrl+Shift+Tab goes back' (WaitOpened 'data.bin') "title='$(Title)'"

    [void][W]::Drop($main, @($empty, $text))
    Check 'dropped files open; one that is open gets no second tab' ((WaitFor { (TabNames).Count -eq 3 }) -and (WaitOpened 'Grüße & notes.txt')) "tabs='$((TabNames) -join '|')' title='$(Title)'"
    [void][W]::Drop($editor, @($empty))
    Check 'also when dropped on the editor area' ((WaitOpened 'empty.txt') -and (Status)[1] -eq '0 bytes (0x0)') "title='$(Title)' status='$((Status) -join '|')'"

    [void][W]::Drop($main, @("$fx\missing.txt"))
    Check 'a missing file says so in its tab' ((WaitOpened 'missing.txt') -and (Status)[0] -like 'Failed: *') "status='$((Status) -join '|')'"
    [void][W]::Drop($main, @("$fx\folder"))
    Check 'a folder says so, too' ((WaitOpened 'folder') -and (Status)[0] -eq 'Failed: this is a folder') "status='$((Status) -join '|')'"

    $why = ''; try { [IO.File]::Open($data, 'Open', 'ReadWrite', 'ReadWrite, Delete').Close() } catch { $why = "$_" }
    Check 'other programs can still write to an open file' (-not $why) $why
    1..5 | ForEach-Object { Chord 0x11 0x57 }
    Check 'Ctrl+W closes the tabs one by one' (WaitFor { (TabNames).Count -eq 0 -and (Status)[0] -eq 'Ready' }) "tabs='$((TabNames) -join '|')'"
    Chord 0x11 0x57
    Check 'and does nothing without a tab' ((Title) -eq 'Oxied') "title='$(Title)'"
    $code = Quit; Check 'it closes cleanly after that' ($code -eq 0) "exit=$code"

    Check 'the files are as before' ((& $hashes) -eq $before) 'changed'
} catch { Check 'the script ran to its end' $false "$_ at line $($_.InvocationInfo.ScriptLineNumber)" }
finally { if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() } }
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "$failures failure(s)"
exit $failures
