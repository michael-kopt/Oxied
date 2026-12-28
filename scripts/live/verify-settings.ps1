# The path over a tab, the clipboard history by its keys, the settings window,
# values that are only in ox.ini, and the portable program with its data beside.
#   pwsh -STA -File scripts\live\verify-settings.ps1 -Exe <ox.exe> -Root <folder for tests>
param([Parameter(Mandatory)][string]$Exe, [Parameter(Mandatory)][string]$Root)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'guard.ps1'); Assert-TestPath $Root
. (Join-Path $PSScriptRoot 'common.ps1')
$fx = Join-Path $Root 'settings'; Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue; [void][IO.Directory]::CreateDirectory($fx)
Add-Type 'using System;using System.Runtime.InteropServices;public static class Big{[DllImport("user32.dll")]public static extern bool IsZoomed(IntPtr h);}'
function State { "$(Title) # $((Status) -join ' | ')" }
# What is shown over a tab while the mouse is on it.
function Over([int]$index) {
    if (-not (WaitFor { [W]::Front($script:main) } 2000)) { throw 'not in front' }
    $x, $y = TabPlace $index; [void][W]::SetCursorPos($x, $y + 200); Start-Sleep -Milliseconds 700
    [void][W]::SetCursorPos($x - 3, $y); Start-Sleep -Milliseconds 100; [W]::mouse_event(1, 2, 0, 0, [UIntPtr]::Zero); $script:tip = 0
    [void](WaitFor {
        $at = 0
        while (($at = [W]::FindWindowEx(0, $at, 'tooltips_class32', 0)) -ne 0) { if ([W]::IsWindowVisible($at)) { $script:tip = $at; return $true } }
        $false
    } 3000)
    if ($script:tip -eq 0) { return 'nothing' }
    [Windows.Automation.AutomationElement]::FromHandle($script:tip).Current.Name
}
function IniOf([string]$folder) { Get-Content (Join-Path $folder 'ox.ini') -Raw }
function Section([string]$ini, [string]$name) { [regex]::Match($ini, "(?s)\[$name\]\r?\n(.*?)(\r?\n\[|$)").Groups[1].Value }
function Fonts($box) {
    $h = [W]::FindWindowEx($box, 0, 'ComboBox', 0)
    for ($i = 0; $i -lt [int][M]::SendMessageW($h, 0x146, 0, 0); $i++) { $t = [Text.StringBuilder]::new(200); [void][ComboText]::SendMessageW($h, 0x148, $i, $t); "$t" }
}
Add-Type 'using System;using System.Text;using System.Runtime.InteropServices;public static class ComboText{[DllImport("user32.dll",CharSet=CharSet.Unicode)]public static extern IntPtr SendMessageW(IntPtr h,uint m,IntPtr w,StringBuilder l);}'
function SumOf($image, [Drawing.Rectangle]$area) {
    $part = $image.Clone($area, $image.PixelFormat); $stream = [IO.MemoryStream]::new(); $part.Save($stream, [Drawing.Imaging.ImageFormat]::Bmp); $part.Dispose()
    [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stream.ToArray()))
}
# The upper part of the text view, without its scroll bars.
function Sum([string]$name) {
    $i = Picture $name; $r = [W+RECT]::new(); [void][W]::GetWindowRect($main, [ref]$r); $v = [W+RECT]::new(); [void][W]::GetWindowRect($textView, [ref]$v)
    SumOf $i ([Drawing.Rectangle]::new($v.L - $r.L, $v.T - $r.T, $v.R - $v.L - 40, [int](($v.B - $v.T) * 0.8))); $i.Dispose()
}
function TabWidth([int]$index) { [void][W]::SetThreadDpiAwarenessContext(-4); [int][Acc]::Place($tabStrip, $index + 1)[2] }
function TabSum([int]$index) {
    $i = Picture 'settings-tab'; $r = [W+RECT]::new(); [void][W]::GetWindowRect($main, [ref]$r); $at = [Acc]::Place($tabStrip, $index + 1)
    SumOf $i ([Drawing.Rectangle]::new([int]$at[0] - $r.L, [int]$at[1] - $r.T, [int]$at[2], [int]$at[3])); $i.Dispose()
}
function Screen([string]$name) {
    $all = [Windows.Forms.Screen]::PrimaryScreen.Bounds; $i = [Drawing.Bitmap]::new($all.Width, $all.Height); $g = [Drawing.Graphics]::FromImage($i)
    $g.CopyFromScreen($all.Location, [Drawing.Point]::Empty, $all.Size); $g.Dispose(); $i.Save((Join-Path $TestOut "$name.png")); $i
}
$normal = Join-Path $TestData 'Oxied'
try {
    $deep = "$fx\a folder & more\$('long' * 20)"; [void][IO.Directory]::CreateDirectory($deep); $file = "$deep\file.abc"; [IO.File]::WriteAllText($file, '{"a": 1234567890}')
    Launch $file; [void](WaitOpened 'file.abc'); Chord 0x11 0x4E; [void](WaitFor { (TabNames).Count -eq 2 })
    Check 'the window opens maximized' ([Big]::IsZoomed($main)) ''; (Picture 'settings-maximized').Dispose()
    $seen = Over 0; Check 'the full path is shown over a tab' (($seen -replace '[\r\n]' -replace '  ', ' ') -eq ($file -replace '& ')) $seen
    if ($tip -ne 0) { (Picture 'settings-tip' $tip).Dispose() }
    $seen = Over 1; Check 'and the name of a file that is not saved yet' ($seen -eq 'new 1') $seen

    Keys 'one'; Chord 0x10 0x24; Chord 0x11 0x43; Chord @() 0x23; Chord 0x11, 0x10 0x48
    $box = PanelOf 'Clipboard History'; Check 'Ctrl+Shift+H shows the clipboard history' ($box -ne 0 -and "$(PanelRows $box)" -match 'one') "$box"
    BoxKeys $box '{ENTER}'; BoxKeys $box '{ESC}'; Check 'and Enter pastes from it' (Has 'oneone') $seen
    Check 'it is beside Paste in the menu' (([M]::Items($main, 'Edit') -join '|') -match 'Paste Special\|Clipboard History…\t?Ctrl\+Shift\+H') ([M]::Items($main, 'Edit') -join '|')

    Menu 'Settings/Settings…'; [void](WaitFor { (Box 'Settings') -ne 0 }); $box = Box 'Settings'; $text = BoxText $box
    Check 'the window has the settings' ($text -match 'Theme' -and $text -match 'Indent with spaces' -and $text -match 'Edit > Clipboard History' -and $text -match 'beside ox.exe') $text
    (Picture 'settings-light' $box).Dispose()
    BoxKeys $box '%t0{ENTER}'; Check 'what cannot be is told' ((BoxText $box) -match 'from 1 to 16') (BoxText $box)
    BoxKeys $box '%t3%d%s{ENTER}'; [void](WaitFor { [W]::IsWindowEnabled($main) })
    $ini = IniOf $normal; Check 'ox.ini has what was changed' ($ini -match '(?m)^tab=3\r?$' -and $ini -match '(?m)^theme=2\r?$' -and $ini -match '(?m)^tab_spaces=1\r?$') $ini
    Check 'and all other values with their limits' ($ini -match '(?m)^# .+ \(8 to 65536\)\r?\n#cache_mb=128' -and $ini -match '#dark\.text=#' -and $ini -match '#files\.json=\.json') $ini
    Chord 0x11 0x23; Chord @() 0x0D; Chord @() 0x09; Check 'Tab types spaces now' (Has "oneone`r`n   ") $seen; Chord 0x11 0x23
    Menu 'Settings/Settings…'; [void](WaitFor { (Box 'Settings') -ne 0 }); (Picture 'settings-dark' (Box 'Settings')).Dispose(); BoxKeys (Box 'Settings') '%l{ESC}'
    Check 'Esc changes nothing' ((IniOf $normal) -eq $ini) ''
    [void](Over 0); if ($tip -ne 0) { (Picture 'settings-tip-dark' $tip).Dispose() }

    # Sections, fonts and icons.
    $heads = [regex]::Matches($ini, '(?m)^\[(.+)\]\r?$').ForEach({ $_.Groups[1].Value }) -join ','
    Check 'ox.ini has sections' ($heads -eq 'Display,Editing,Files,Kept changes,Clipboard and filling,Search and compare,Highlighting,Input,Light theme,Dark theme,Languages,Icons,Shortcuts') $heads
    Check 'and each value is in its own' ((Section $ini 'Display') -match 'theme=2' -and (Section $ini 'Dark theme') -match '#dark\.text' -and (Section $ini 'Shortcuts') -match '#key\.find=' -and (Section $ini 'Files') -match '#cache_mb') $heads
    Menu 'Settings/Settings…'; [void](WaitFor { (Box 'Settings') -ne 0 }); $box = Box 'Settings'; $fonts = Fonts $box
    Check 'the fonts of one width can be chosen' ('Consolas' -in $fonts -and 'Courier New' -in $fonts -and 'Segoe UI' -notin $fonts -and 'Arial' -notin $fonts) "$fonts"
    BoxKeys $box '%f%{DOWN}'; Start-Sleep -Milliseconds 300; (Screen 'settings-fonts').Dispose(); BoxKeys $box '{ESC}{ESC}'; [void](WaitFor { [W]::IsWindowEnabled($main) })
    $before = Sum 'settings-font-before'; Options '%f{DOWN}%z{DEL}{DEL}14'; Start-Sleep -Milliseconds 400; $after = Sum 'settings-font-after'
    Check 'a font is used at once' ($before -ne $after -and (Section (IniOf $normal) 'Display') -match '(?m)^font=Courier New\r?$') (Section (IniOf $normal) 'Display')
    Options '%f{UP}%z{DEL}{DEL}10'; $generic = TabWidth 0; (Picture 'settings-icons-generic').Dispose(); $first = TabSum 0
    Options '%n'; $none = TabWidth 0; (Picture 'settings-icons-none').Dispose()
    Check 'tabs can have no icons' ($generic - $none -ge 14) "$generic with, $none without"
    Options '%y'; [void](WaitFor { (TabSum 0) -ne $first } 5000); Start-Sleep -Milliseconds 500; (Picture 'settings-icons-system').Dispose()
    Check 'or those of Windows' ((TabWidth 0) -eq $generic -and (TabSum 0) -ne $first -and (IniOf $normal) -match '(?m)^icons=system') "$(TabWidth 0)"
    Options '%g'; Check 'and those by type again' ((TabSum 0) -eq $first) ''; $ini = IniOf $normal

    # A change by hand while the program runs stays when it writes the file.
    [IO.File]::WriteAllText("$normal\ox.ini", ($ini -replace "font_size=10", "font_size=16") + "window_maximized=0`nwindow_width=700`nfiles.json=.abc`nhistory_items=1`nbytes_per_row=8`ndark.ground=#102030`n")
    Options '%h'; Options '%h'; $now = IniOf $normal
    Check 'what the user writes into ox.ini stays' ($now -match '(?m)^window_width=700' -and $now -match '(?m)^clipboard_history=1') $now
    $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"
    Launch -Keep '--no-session', $file; [void](WaitOpened 'file.abc'); $r = [W+RECT]::new(); [void][W]::SetThreadDpiAwarenessContext(-4); [void][W]::GetWindowRect($main, [ref]$r)
    Check 'the size of the window comes from ox.ini' ([Math]::Abs(($r.R - $r.L) / ($r.B - $r.T) - 700 / 760) -lt 0.02) "$($r.R - $r.L) x $($r.B - $r.T)"
    Check 'and the names of files for a language' (([M]::Items($main, 'Language')) -contains '*JSON') "$([M]::Items($main, 'Language'))"
    $image = Picture 'settings-ini'; $color = $image.GetPixel([int]($image.Width / 2), [int]($image.Height * 0.7)); $image.Dispose()
    Check 'and the colors' ('{0:X2}{1:X2}{2:X2}' -f $color.R, $color.G, $color.B -eq '102030') "$color"
    Choose 111; Start-Sleep -Milliseconds 300; Check 'and the bytes in a row' (@((ViewText $hexView) -split "`n" -match '^[0-9A-F]+: ').Count -eq 3) (ViewText $hexView)
    $code = Quit

    # A file of the first version, without sections.
    [IO.File]::WriteAllText("$normal\ox.ini", "# Settings of Oxied. Changes count from the next start.`n# mine`ntab=5`n`n# Window`n# Size of the window at the start, at 96 DPI (200 to 20000)`n#window_width=1200`nfuture=1`nkey.find=Ctrl+F9`n")
    Launch -Keep '--no-session', $file; [void](WaitOpened 'file.abc'); Options '%s'; $now = IniOf $normal
    Check 'a file without sections is sorted' ((Section $now 'Editing') -match '# mine\r?\ntab=5' -and (Section $now 'Shortcuts') -match '(?m)^key\.find=Ctrl\+F9' -and (Section $now 'Other') -match 'future=1' -and [regex]::Matches($now, 'window_width').Count -eq 1) $now
    $code = Quit

    # The program that takes everything along.
    $own = "$fx\stick"; [void][IO.Directory]::CreateDirectory($own); $usual = $Exe; $Exe = "$own\ox-portable.exe"; Copy-Item $usual $Exe
    Launch; Chord 0x11 0x4E; Keys 'not saved'; Start-Sleep 2
    Options '%p'; Check 'the program can be made portable' ((Asked) -and (Question) -match 'ox\.ini') 'no message'; Dismiss 0x0D
    Check 'then its settings are beside it' (Test-Path "$own\ox.ini") ''; $code = Quit; Check 'it closes cleanly after that' ($code -eq 0) "exit=$code"
    Check 'the changes wait for the next start' ((Test-Path "$normal\session") -and -not (Test-Path "$own\data\session")) ''
    Launch -Keep; Check 'they come along' ((WaitFor { (Title) -match 'new' }) -and (Has 'not saved')) "$(State) $seen"
    Check 'and nothing of them stays behind' ((Test-Path "$own\data\session") -and -not (Test-Path "$normal\session")) ''
    Check 'the note about the move is gone' ((IniOf $own) -notmatch 'move_data_from') ''
    # The usual one beside it is another program.
    $info = [Diagnostics.ProcessStartInfo]::new($usual); $info.UseShellExecute = $false; $info.ArgumentList.Add($file); $info.Environment['LOCALAPPDATA'] = $info.Environment['APPDATA'] = $TestData
    $q = [Diagnostics.Process]::Start($info); $up = WaitFor { $q.Refresh(); $q.HasExited -or $q.MainWindowHandle -ne 0 } 10000
    Check 'an installed one runs beside it' ($up -and -not $q.HasExited) ''; if (-not $q.HasExited) { [void]$q.CloseMainWindow(); if (-not $q.WaitForExit(5000)) { $q.Kill(); $q.WaitForExit() } }
    Options '%p'; Check 'but its changes are not mixed with those' ((Asked) -and (Question) -match 'other tabs or changes') 'no message'; Dismiss 0x0D
    $code = Quit
    if (Test-Path "$own\ox.ini") { Remove-Item "$normal\session" -Recurse -Force -ErrorAction SilentlyContinue; Launch -Keep; Options '%p'; [void](Asked); Dismiss 0x0D; $code = Quit }
    Launch -Keep; Check 'it can be undone' ((WaitFor { (Title) -match 'new' }) -and (Has 'not saved') -and -not (Test-Path "$own\ox.ini") -and (Test-Path "$normal\session")) "$(State) $seen"
    $code = Quit; Check 'it closes cleanly at the end' ($code -eq 0) "exit=$code"
} catch { Check 'the script ran to its end' $false "$_ at line $($_.InvocationInfo.ScriptLineNumber)"; try { (Picture "$([IO.Path]::GetFileNameWithoutExtension($PSCommandPath))-failed").Dispose() } catch {} }
finally { if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() } }
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "$failures failure(s)"
exit $failures
