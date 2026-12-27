# M3: saving, with everything that can get in its way, and patching in place.
param([Parameter(Mandatory)][string]$Exe, [string]$Root)
. (Join-Path $PSScriptRoot 'guard.ps1')
if (-not $Root) { $Root = $TestWork }
Assert-TestPath $Root
. (Join-Path $PSScriptRoot 'common.ps1')
$fx = Join-Path $Root 'save-fixture'
if (Test-Path $fx) { icacls $fx /reset /T /Q | Out-Null }
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue; [void][IO.Directory]::CreateDirectory($fx)
$text = "$fx\text.txt"; $big = "$fx\big.bin"
function Bytes([string]$path) { [Convert]::ToHexString([IO.File]::ReadAllBytes($path)) }
function Saved { WaitFor { (Title) -notmatch '^\*' -and (Status)[6] -eq '' } 20000 }
function Unfinished { @(Get-ChildItem $fx -Filter *.ox-new -Recurse -Force).Count }
function Hash([string]$path) { $f = [IO.File]::Open($path, 'Open', 'Read', 'ReadWrite, Delete'); try { [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($f)) } finally { $f.Close() } }
function FileId([string]$path) { (fsutil file queryFileID $path) -join '' }
try {
    # A byte that is no UTF-8 has to stay what it is.
    $start = [byte[]](0xEF, 0xBB, 0xBF) + [Text.Encoding]::ASCII.GetBytes("one`r`ntwo`n") + [byte[]](0xFF, 10)
    [IO.File]::WriteAllBytes($text, $start); $born = [datetime]'2020-02-03T04:05:06'; [IO.File]::SetCreationTime($text, $born)
    Set-Content "$text`:note" 'a stream'; icacls $text /grant '*S-1-5-7:(R)' /Q | Out-Null; [IO.File]::SetAttributes($text, 'Hidden, Archive')
    Launch $text; [void](WaitOpened 'text.txt'); Keys 'x'; Chord 0x11 0x53
    Check 'Ctrl+S saves' (Saved) "'$(Title)' '$((Status) -join '|')'"
    $want = 'EFBBBF78' + [Convert]::ToHexString($start).Substring(6)
    Check 'exactly these bytes' ((Bytes $text) -eq $want) (Bytes $text)
    Check 'its stream, permissions, attributes and age stay' ((Get-Content "$text`:note") -eq 'a stream' -and (icacls $text) -match 'ANONYMOUS' -and [IO.File]::GetAttributes($text).HasFlag([IO.FileAttributes]::Hidden) -and [IO.File]::GetCreationTime($text) -eq $born) "$(icacls $text) $([IO.File]::GetAttributes($text)) $([IO.File]::GetCreationTime($text))"
    [IO.File]::SetAttributes($text, 'Normal')
    Chord 0x11 0x5A; Check 'undo goes on after it' (WaitFor { (Title) -eq '*text.txt - Oxied' }) "'$(Title)'"
    Chord 0x11 0x53; [void](Saved); Check 'and can be saved' ((Bytes $text) -eq [Convert]::ToHexString($start)) (Bytes $text)
    Chord 0x11 0x59; Check 'redo, too' (WaitFor { (ViewText $textView) -match '^xone' }) "'$(ViewText $textView)'"; Chord 0x11 0x53; [void](Saved)

    Keys 'y'; [IO.File]::WriteAllText($text, 'from outside'); Chord 0x11 0x53
    Check 'a file that was changed is not replaced without asking' ((Asked) -and [IO.File]::ReadAllText($text) -eq 'from outside') 'not asked'
    Answer 'n'; if (Asked 1500) { Answer 'n' }
    Check 'No leaves it' ([IO.File]::ReadAllText($text) -eq 'from outside' -and (Title) -match '^\*') "'$(Title)'"
    Chord 0x11 0x53; Answer 'y'; Check 'Yes replaces it' ((Saved) -and (Bytes $text).StartsWith('EFBBBF7879')) (Bytes $text)

    [IO.File]::SetAttributes($text, 'ReadOnly'); Keys 'z'; Chord 0x11 0x53
    Check 'a read-only file is refused with the reason' ((Asked) -and (Question) -match 'read-only') "'$(Question)'"; Dismiss 0x0D; [IO.File]::SetAttributes($text, 'Normal')
    $lock = [IO.File]::Open($text, 'Open', 'Read', 'Read'); Chord 0x11 0x53
    Check 'so is one that is in use' ((Asked) -and (Question) -match 'was not saved') "'$(Question)'"; (Picture 'save-refused').Dispose(); Dismiss 0x0D; $lock.Close(); $lock = $null
    icacls $fx /deny '*S-1-1-0:(WD)' /Q | Out-Null; Chord 0x11 0x53
    Check 'and one in a folder that refuses' ((Asked) -and (Question) -match 'denied') "'$(Question)'"; Dismiss 0x0D; icacls $fx /remove:d '*S-1-1-0' /Q | Out-Null
    Check 'the changes are still there, and no files are left' ((Title) -match '^\*' -and (Unfinished) -eq 0) "'$(Title)' $(Unfinished)"
    Chord 0x11 0x53; Check 'then it works' (Saved) "'$((Status) -join '|')'"
    [void](New-Item -ItemType HardLink "$fx\second.txt" -Value $text); Keys 'q'; Chord 0x11 0x53
    Check 'a file with two names is asked about' ((Asked) -and (Question) -match 'hard links') "'$(Question)'"
    Answer 'y'; Check 'and becomes one of its own' ((Saved) -and (Bytes $text) -ne (Bytes "$fx\second.txt")) 'the same'
    Keys 'gone'; Remove-Item $text; Chord 0x11 0x53; Check 'a deleted file is written again' ((Saved) -and (Test-Path $text)) "'$((Status) -join '|')'"

    Chord 0x11 0x4E; Keys 'fresh'; Chord 0x11 0x53; TypePath "$fx\fresh.txt"
    Check 'a new tab asks for a name, and has it then' ((WaitFor { (Title) -eq 'fresh.txt - Oxied' }) -and [IO.File]::ReadAllText("$fx\fresh.txt") -ceq 'fresh') "'$(Title)'"
    Chord 0x11 0x41; Choose 165; TypePath "$fx\part.txt"
    Check 'a selection can be written' (WaitFor { (Test-Path "$fx\part.txt") -and [IO.File]::ReadAllText("$fx\part.txt") -ceq 'fresh' }) 'not written'
    Chord 0x11 0x23; Keys '!'; Chord 0x11 0x57; Answer 'y'
    Check 'a tab can be saved while it closes' ((WaitFor { (TabNames) -notcontains 'fresh.txt' -and (TabNames).Count -eq 1 }) -and [IO.File]::ReadAllText("$fx\fresh.txt") -ceq 'fresh!') "$(TabNames)"
    $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"

    # A large file, saved as a whole and then in place.
    $all = [byte[]]::new(150MB); [Random]::new(5).NextBytes($all); $all[0] = 0; [IO.File]::WriteAllBytes($big, $all)
    Launch $big; [void](WaitOpened 'big.bin'); GoTo '1000000'; Chord @() 0x2D; Keys '4142'; [void](WaitFor { (Title) -match '^\*' }); Chord 0x11 0x53
    Check 'a large file is saved' (Saved) "'$((Status) -join '|')'"
    $list = [Collections.Generic.List[byte]]::new($all); $list.InsertRange(1000000, [byte[]](0x41, 0x42)); $want = $list.ToArray()
    Check 'and is right to the last byte' ((Hash $big) -eq [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($want))) 'another hash'
    Chord @() 0x2D; $id = FileId $big
    foreach ($at in 500, 70000000, 150000000) { GoTo "$at"; Keys '5A5B5C'; $want[$at] = 0x5A; $want[$at + 1] = 0x5B; $want[$at + 2] = 0x5C }
    [void](WaitFor { (BytesAt 150000000 3) -eq 'Z[\' }); Choose 164
    Check 'writing in place asks, with the numbers' ((Asked) -and (Question) -match '9 bytes.* 3 places') "'$(Question)'"
    (Picture 'save-patch').Dispose(); Answer 'y'
    Check 'it is done' (Saved) "'$((Status) -join '|')'"
    Check 'only these bytes changed' ((Hash $big) -eq [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($want))) 'another hash'
    Check 'and it is the same file' ((FileId $big) -eq $id -and (Unfinished) -eq 0) (FileId $big)
    Chord 0x11 0x5A; Check 'undo knows the old bytes' (WaitFor { (BytesAt 150000000 1) -ne 'Z' -and (Title) -match '^\*' }) "'$(Title)'"
    Chord 0x11 0x59; [void](WaitFor { (Title) -notmatch '^\*' })
    $code = Quit; Check 'it closes cleanly after that' ($code -eq 0) "exit=$code"

    if (Test-Path "$TestFixtures\huge.bin") {
        Launch "$TestFixtures\huge.bin"; [void](WaitOpened 'huge.bin'); Chord @() 0x2D; Keys '41'; [void](WaitFor { (Title) -match '^\*' }); Chord 0x11 0x53
        Check 'a disk that is too small is told before anything is written' ((Asked 15000) -and (Question) -match 'free, but') "'$(Question)'"; Dismiss 0x0D; Chord 0x11 0x57; Answer 'n'; $code = Quit
    } else { Write-Host 'INFO no huge.bin, so the full disk is not tried' }
} catch { Check 'the script ran to its end' $false "$_ at line $($_.InvocationInfo.ScriptLineNumber)" }
finally { if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() }; if ($lock) { $lock.Close() } }
icacls $fx /reset /T /Q | Out-Null; Remove-Item $fx, $TestData -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "$failures failure(s)"
exit $failures
