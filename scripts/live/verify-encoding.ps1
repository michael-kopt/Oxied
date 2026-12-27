# M4: reading with another encoding, converting with a preview and undo, line
# endings, and what is remembered. Menu numbers are those of app/convert.rs.
param([Parameter(Mandatory)][string]$Exe, [string]$Root)
. (Join-Path $PSScriptRoot 'guard.ps1')
if (-not $Root) { $Root = $TestWork }
Assert-TestPath $Root
. (Join-Path $PSScriptRoot 'common.ps1')
$fx = Join-Path $Root 'encoding-fixture'
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue; [void][IO.Directory]::CreateDirectory($fx)
$old = "$fx\old.txt"; $text = "$fx\text.txt"; $mixed = "$fx\mixed.txt"; $big = "$fx\big.txt"; $bad = "$fx\bad.txt"
Add-Type @'
using System; using System.Text; using System.Runtime.InteropServices;
public static class M {
    [DllImport("user32.dll")] static extern IntPtr GetMenu(IntPtr h);
    [DllImport("user32.dll")] static extern int GetMenuItemCount(IntPtr m);
    [DllImport("user32.dll")] static extern IntPtr GetSubMenu(IntPtr m, int at);
    [DllImport("user32.dll")] static extern uint GetMenuState(IntPtr m, uint id, uint flags);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetMenuStringW(IntPtr m, uint at, StringBuilder text, int size, uint flags);
    // All entries under a path like "Encoding/Character Sets", checked ones with a star.
    public static string[] Items(IntPtr window, string path) {
        var menu = GetMenu(window);
        foreach (var name in path.Split('/')) {
            var found = IntPtr.Zero;
            for (int i = 0; i < GetMenuItemCount(menu); i++) if (Name(menu, i) == name) found = GetSubMenu(menu, i);
            menu = found;
        }
        var all = new string[Math.Max(0, GetMenuItemCount(menu))];
        for (int i = 0; i < all.Length; i++) all[i] = ((GetMenuState(menu, (uint)i, 0x400) & 8) != 0 && GetSubMenu(menu, i) == IntPtr.Zero ? "*" : "") + Name(menu, i);
        return all;
    }
    static string Name(IntPtr menu, int at) { var text = new StringBuilder(200); GetMenuStringW(menu, (uint)at, text, 200, 0x400); return text.ToString().Replace("&", ""); }
}
'@
function Bytes([string]$path) { [Convert]::ToHexString([IO.File]::ReadAllBytes($path)) }
function Hex([byte[]]$bytes) { [Convert]::ToHexString($bytes) }
function First { ((ViewText $textView) -split "`n")[0].Trim() }
function Says([int]$part, [string]$want) { WaitFor { (Status)[$part] -eq $want } }
function Line { "'$((Status) -join '|')' first='$(First)'" }
function Save { Chord 0x11 0x53; [void](WaitFor { (Title) -notmatch '^\*' -and (Status)[6] -eq '' } 20000) }
function Marked([string]$path) { @([M]::Items($main, $path) -match '^\*') -join ',' }
try {
    $cyrillic = [byte[]](0xCF, 0xF0, 0xE8, 0xE2, 0xE5, 0xF2, 13, 10, 0xEC, 0xE8, 0xF0, 13, 10)
    [IO.File]::WriteAllBytes($old, $cyrillic); $greeting = 'Привет'
    Launch $old; [void](WaitOpened 'old.txt')
    Check 'a guess is named as one' (Says 4 'Windows-1252 (guess)') (Line)
    $menu = [M]::Items($main, 'Encoding')
    Check 'the menu begins as that of Notepad++' (($menu[0..4] -join '|') -match '^\*ANSI \(Windows-1252\)\|UTF-8\|UTF-8-BOM\|UTF-16 BE BOM\|UTF-16 LE BOM$') ($menu -join '|')
    $sets = [M]::Items($main, 'Encoding/Character Sets')
    Check 'and has its 16 groups in its order' (($sets[0..15] -join ',') -eq 'Arabic,Baltic,Celtic,Cyrillic,Central European,Chinese,Eastern European,Greek,Hebrew,Japanese,Korean,North European,Thai,Turkish,Western European,Vietnamese') ($sets -join ',')
    Choose 218
    Check 'another set reads the bytes anew' ((Says 4 'Windows-1251') -and (First) -eq $greeting) (Line)
    Check 'and changes nothing' ((Title) -eq 'old.txt - Oxied' -and (Bytes $old) -eq (Hex $cyrillic)) (Title)
    Check 'the menu marks it' ((Marked 'Encoding/Character Sets/Cyrillic') -eq '*Windows-1251' -and (Marked 'Encoding') -eq '') "$(Marked 'Encoding/Character Sets/Cyrillic') $(Marked 'Encoding')"
    Check 'line endings are named' (Says 5 'CR LF') (Line)

    Chord 0x11 0x23; Choose 291
    Check 'converting asks first' ((Asked) -and (Question) -match 'from Windows-1251 to UTF-8-BOM\?') "'$(Question)'"
    (Picture 'encoding-asked').Dispose(); Answer 'n'; Start-Sleep -Milliseconds 300
    Check 'No changes nothing' ((Title) -eq 'old.txt - Oxied' -and (Status)[4] -eq 'Windows-1251') (Line)
    Choose 291; Answer 'y'
    Check 'Yes converts' ((Says 4 'UTF-8-BOM') -and (First) -eq $greeting -and (Title) -eq '*old.txt - Oxied') (Line)
    Check 'the file stays as it is' ((Bytes $old) -eq (Hex $cyrillic)) (Bytes $old)
    Keys '!'; Save; $want = Hex ([byte[]](0xEF, 0xBB, 0xBF) + [Text.Encoding]::UTF8.GetBytes("$greeting`r`nмир`r`n!"))
    Check 'the caret stays, and saving writes the new bytes' ((Bytes $old) -eq $want) (Bytes $old)
    Chord 0x11 0x5A; Chord 0x11 0x5A
    Check 'undo brings the old encoding back' ((Says 4 'Windows-1251') -and (First) -eq $greeting) (Line)
    Save; Check 'with the old bytes' ((Bytes $old) -eq (Hex $cyrillic)) (Bytes $old)
    Chord 0x11 0x59; Check 'and redo the new one' (Says 4 'UTF-8-BOM') (Line)
    $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"
    Launch -Keep; [void](WaitOpened '*old.txt')
    Check 'the next start still knows the encoding' ((Says 4 'UTF-8-BOM') -and (First) -eq $greeting) (Line)
    $code = Quit

    [IO.File]::WriteAllText($text, "aЖ`n日本 😀`n", [Text.UTF8Encoding]::new($false))
    Launch $text; [void](WaitOpened 'text.txt'); Choose 290
    Check 'what is not in the other encoding is told with its place' ((Asked) -and (Question) -match 'Offset 1 \(0x1\): Ж\s+U\+0416' -and (Question) -match 'Offset 4 ' -and (Question) -match '4 characters') "'$(Question)'"
    (Picture 'encoding-lacking').Dispose(); Dismiss 0x0D
    Check 'and nothing is converted' ((Title) -eq 'text.txt - Oxied' -and (Status)[4] -eq 'UTF-8') (Line)
    Choose 293; Answer 'y'; [void](Says 4 'UTF-16 LE BOM'); Save
    Check 'UTF-16 gets its mark' ((Bytes $text) -eq (Hex ([byte[]](0xFF, 0xFE) + [Text.Encoding]::Unicode.GetBytes("aЖ`n日本 😀`n")))) (Bytes $text)
    Choose 301; Answer 'y'; [void](Says 4 'UTF-16 LE'); Save
    Check 'which can go alone' ((Bytes $text) -eq (Hex ([Text.Encoding]::Unicode.GetBytes("aЖ`n日本 😀`n")))) (Bytes $text)
    Choose 323; Answer 'y'; Check 'another set can be converted to' ((Says 4 'GB18030') -and (First) -eq 'aЖ') (Line)
    Chord 0x11 0x23; Keys '中'; Save
    [Text.Encoding]::RegisterProvider([Text.CodePagesEncodingProvider]::Instance)
    Check 'and typed in' ((Bytes $text) -eq (Hex ([Text.Encoding]::GetEncoding(54936).GetBytes("aЖ`n日本 😀`n中")))) (Bytes $text)
    $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"

    $lines = [byte[]](0xFF) + [Text.Encoding]::ASCII.GetBytes("one`r`ntwo`nthree`rfour"); [IO.File]::WriteAllBytes($mixed, $lines)
    Launch $mixed; [void](WaitOpened 'mixed.txt'); Choose 200
    Check 'mixed line endings are noticed' (Says 5 'Mixed') (Line)
    Chord 0x11 0x24; Keys 'x'; Save
    Check 'an edit leaves them, and bytes that are no text' ((Bytes $mixed) -eq '78' + (Hex $lines)) (Bytes $mixed)
    Choose 381; [void](Says 5 'LF'); Save
    Check 'converting them changes only them' ((Bytes $mixed) -eq '78FF' + (Hex ([Text.Encoding]::ASCII.GetBytes("one`ntwo`nthree`nfour")))) (Bytes $mixed)
    Check 'the menu marks them' ((Marked 'Encoding/Convert Line Endings') -match 'LF') (Marked 'Encoding/Convert Line Endings')
    Chord 0x11 0x5A; Check 'undo brings them back' (Says 5 'Mixed') (Line)
    Choose 390; Save
    Check 'a line break at the end can be added on saving' ((Bytes $mixed) -match '666F7572(0D)?0A$') (Bytes $mixed)
    $size = [IO.FileInfo]::new($mixed).Length; Chord 0x11 0x24; Keys 'y'; Save
    Check 'but only one' ([IO.FileInfo]::new($mixed).Length -eq $size + 1) (Bytes $mixed)
    Choose 212; Choose 199
    Check 'ANSI can mean another set' ((WaitFor { [M]::Items($main, 'Encoding')[0] -eq '*ANSI (ISO 8859-5)' })) ([M]::Items($main, 'Encoding')[0])
    $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"
    Launch -Keep; [void](WaitOpened 'mixed.txt')
    Check 'also after the next start' ([M]::Items($main, 'Encoding')[0] -match 'ISO 8859-5' -and (Marked 'Encoding') -match 'End with') "$([M]::Items($main, 'Encoding')[0]) $(Marked 'Encoding')"
    $code = Quit

    # Large enough for a file of its own, and stopped once.
    $part = [Text.Encoding]::UTF8.GetBytes(('Grüße, κόσμε, 世界 und eine Zeile Text' + "`r`n") * 20000)
    $f = [IO.File]::Create($big); foreach ($i in 1..120) { $f.Write($part) }; $f.Close(); $before = (Get-FileHash $big).Hash
    Launch $big; [void](WaitOpened 'big.txt'); [void](WaitFor { (Status)[6] -eq '' } 30000)
    $sw = [Diagnostics.Stopwatch]::StartNew(); Choose 293
    Check 'a large file is looked at in the background' (WaitFor { (Status)[6] -match '^Converting' } 3000) (Line)
    Choose 293; Check 'that can be stopped' ((Says 6 '') -and -not (Asked 1500) -and (Status)[4] -eq 'UTF-8') (Line)
    $sw.Restart(); Choose 293; $asked = Asked 60000; $scan = $sw.ElapsedMilliseconds
    Answer 'y'; $sw.Restart(); $done = WaitFor { (Status)[4] -eq 'UTF-16 LE BOM' } 60000
    Write-Host "INFO $([Math]::Round([IO.FileInfo]::new($big).Length / 1MB)) MB: seen in $scan ms, converted in $($sw.ElapsedMilliseconds) ms"
    Check 'and is converted' ($asked -and $done -and (First) -match '^Grüße, κόσμε, 世界') (Line)
    Chord 0x11 0x5A; [void](Says 4 'UTF-8'); [void](WaitFor { (Status)[6] -eq '' } 30000)
    Check 'undo gives the file as it was' ((Title) -eq 'big.txt - Oxied' -and (Get-FileHash $big).Hash -eq $before) (Title)
    $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"
} catch { Check 'the script ran to its end' $false "$_ at line $($_.InvocationInfo.ScriptLineNumber)" }
finally { if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() } }
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "$failures failure(s)"
exit $failures
