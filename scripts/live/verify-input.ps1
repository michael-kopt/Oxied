# M2: text from the keyboard, with dead keys and an input method, and the
# clipboard. Changes the keyboard layout of this program only.
param([Parameter(Mandatory)][string]$Exe, [string]$Root)
. (Join-Path $PSScriptRoot 'guard.ps1')
if (-not $Root) { $Root = $TestWork }
Assert-TestPath $Root
. (Join-Path $PSScriptRoot 'common.ps1')
$fx = Join-Path $Root 'input-fixture'
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue; [void][IO.Directory]::CreateDirectory($fx)
$text = "$fx\text.txt"; $old = "$fx\old.txt"; $empty = "$fx\empty.txt"
$latin = [Text.Encoding]::Latin1
[IO.File]::WriteAllText($text, "one`ntwo`nthree`n"); [IO.File]::WriteAllBytes($old, [byte[]](0xCF, 0xF0, 0x81, 0x0D, 0x0A)); [IO.File]::WriteAllText($empty, '')
function Line { (AtCaret $textView 'Line').TrimEnd("`r", "`n") }
# Another layout for the view that has the keyboard, by its number.
function Layout([string]$id) { [void][W]::PostMessage($textView, 0x50, 0, [W]::LoadKeyboardLayout($id, 0)); Start-Sleep -Milliseconds 300 }
# Win+Space until the view has this language, as a user would.
function Language([int]$id) {
    for ($i = 0; $i -lt 5 -and [W]::Language($textView) -ne $id; $i++) { Chord 0x5B 0x20; Start-Sleep -Milliseconds 700 }
    if ([W]::Language($textView) -ne $id) { throw ('the language is {0:X}, not {1:X}' -f [W]::Language($textView), $id) }
}
try {
    Launch '--no-session', $text
    [void](WaitOpened 'text.txt'); Layout '00000409'
    Chord 0x11 0x24; Chord @() 0x23; Keys ' (1) é 漢'
    Check 'typed text is there' (WaitFor { (Line) -eq 'one (1) é 漢' }) "'$(Line)'"
    Keys ([char]::ConvertFromUtf32(0x1F600))
    Check 'and a character of two units' (WaitFor { (Line) -eq "one (1) é 漢$([char]::ConvertFromUtf32(0x1F600))" }) "'$(Line)'"
    Chord 0x11 0x5A
    Check 'a run of typing is undone at once' (WaitFor { (Line) -eq 'one' }) "'$(Line)'"
    Chord @() 0x0D; Keys 'x'; Chord @() 0x09; Keys 'y'; Chord @() 0x08
    $all = Everything; Check 'Enter, Tab and Backspace work, and lines end as before' ($all -ceq "one`nx`t`ntwo`nthree`n") "'$($all | ConvertTo-Json)'"
    1..9 | ForEach-Object { Chord 0x11 0x5A }
    $all = Everything; Check 'undoing it all gives the file' ($all -ceq "one`ntwo`nthree`n" -and (Title) -eq 'text.txt - Oxied') "'$($all | ConvertTo-Json)' '$(Title)'"
    Chord 0x11 0x24; 1..3 | ForEach-Object { Chord 0x10 0x27 }; Chord 0x11 0x58; Chord 0x11 0x23; Chord 0x11 0x56
    $all = Everything; Check 'cut and paste move text' ($all -ceq "`ntwo`nthree`none") "'$($all | ConvertTo-Json)'"
    [Windows.Forms.Clipboard]::SetText("a`r`nb"); Chord 0x11 0x23; Chord 0x11 0x56
    $all = Everything; Check 'text of other programs gets the line ends of the file' ($all -ceq "`ntwo`nthree`nonea`nb") "'$($all | ConvertTo-Json)'"
    Chord 0x11 0x23; Chord @() 0x0D; Layout '00020409'; Chord @() 0xDE; Chord @() 0x45
    Check 'a dead key and a letter are one character' (WaitFor { (Line) -ceq 'é' }) "'$(Line)'"
    Layout '00000409'; [void][W]::UnloadKeyboardLayout([W]::LoadKeyboardLayout('00020409', 0))
    if (-not $env:OXIED_TEST_ROOT) { Write-Host 'INFO input methods are only tried in the virtual machine' } else {
        # The Korean one works as Windows comes. The Japanese one first needs a
        # language feature that only an administrator can add.
        $languages = Get-WinUserLanguageList; $more = Get-WinUserLanguageList; $more.Add('ko-KR')
        try {
            Set-WinUserLanguageList $more -Force -WarningAction SilentlyContinue; Start-Sleep 2
            Chord 0x11 0x23; Chord @() 0x0D; $size = (Status)[1]
            Language 0x412; Start-Sleep 1; Chord @() 0x15; Start-Sleep -Milliseconds 500
            foreach ($key in 0x47, 0x4B, 0x53) { Chord @() $key }   # h, a and n
            Start-Sleep -Milliseconds 500; (Picture 'input-composing').Dispose()
            Check 'composing changes no bytes' ((Status)[1] -eq $size -and (Line) -eq '') "'$((Status)[1])' '$(Line)'"
            $r = [Windows.Forms.Screen]::PrimaryScreen.Bounds; $image = [Drawing.Bitmap]::new($r.Width, $r.Height); $g = [Drawing.Graphics]::FromImage($image)
            Chord @() 0x19; Start-Sleep 1; $g.CopyFromScreen(0, 0, 0, 0, $image.Size); $image.Save("$TestOut\input-screen.png"); $g.Dispose(); $image.Dispose()
            Chord @() 0x1B; Chord @() 0x23
            Check 'leaving the character takes it' (WaitFor { (Line) -eq '한' }) "'$(Line)'"
            Language 0x409; Chord 0x11 0x5A
            Check 'and one undo removes it' (WaitFor { (Line) -eq '' -and (Status)[1] -eq $size }) "'$(Line)' '$((Status)[1])'"
        } finally { Set-WinUserLanguageList $languages -Force -WarningAction SilentlyContinue }
    }
    Check 'the title has a mark' ((Title) -eq '*text.txt - Oxied') "'$(Title)'"
    [void][W]::PostMessage($main, 0x10, 0, 0); Answer 'y'
    Check 'it closes when changes may go' ($p.WaitForExit(5000) -and $p.ExitCode -eq 0) 'still open'

    Launch '--no-session', $old, $empty
    [void](WaitOpened 'empty.txt'); Keys 'new'
    $all = Everything; Check 'an empty file takes text' ($all -ceq 'new') "'$all'"
    Chord 0x11 0x09; [void](WaitOpened 'old.txt'); Chord 0x11 0x24; Keys '漢'
    Check 'a character that the encoding lacks is refused' ((WaitFor { (Status)[2] -match 'U\+6F22' }) -and (Title) -eq 'old.txt - Oxied') "status='$((Status) -join '|')'"
    Keys '€'; Chord @() 0x77
    $all = Everything; Check 'only what was typed is encoded' ($all -eq '80 CF F0 81 0D 0A') "'$all'"
    [void][W]::PostMessage($main, 0x10, 0, 0); Answer 'y'
    Check 'it closes after that' ($p.WaitForExit(5000) -and $p.ExitCode -eq 0) 'still open'
} catch { Check 'the script ran to its end' $false "$_ at line $($_.InvocationInfo.ScriptLineNumber)" }
finally { if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() } }
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "$failures failure(s)"
exit $failures
