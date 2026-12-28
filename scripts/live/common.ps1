# Shared helpers for the live checks. Dot-source after guard.ps1.
# What the controls show is read as a screen reader does, through IAccessible:
# the UI Automation client of PowerShell 7 sees nothing inside these controls.
# The two views have a provider of their own, which it does see.
Add-Type -AssemblyName System.Drawing, System.Windows.Forms, UIAutomationClient, UIAutomationTypes
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class W {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr h);
    [DllImport("user32.dll")] static extern bool AttachThreadInput(uint a, uint b, bool attach);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, IntPtr pid);
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string name, IntPtr title);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern bool IsWindowEnabled(IntPtr h);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowTextW(IntPtr h, System.Text.StringBuilder text, int size);
    public static string TextOf(IntPtr h) { var text = new System.Text.StringBuilder(1000); GetWindowTextW(h, text, 1000); return text.ToString(); }
    [DllImport("user32.dll")] public static extern IntPtr GetLastActivePopup(IntPtr h);
    [DllImport("user32.dll")] public static extern bool RedrawWindow(IntPtr h, IntPtr area, IntPtr region, uint flags);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, int x, int y, int data, UIntPtr extra);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "FindWindowExW")] public static extern IntPtr FindNamed(IntPtr parent, IntPtr after, string name, string title);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint flags);
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr c);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr LoadKeyboardLayout(string id, uint flags);
    [DllImport("user32.dll")] public static extern bool UnloadKeyboardLayout(IntPtr layout);
    [DllImport("user32.dll")] static extern IntPtr GetKeyboardLayout(uint thread);
    public static int Language(IntPtr h) { return (int)(GetKeyboardLayout(GetWindowThreadProcessId(h, IntPtr.Zero)).ToInt64() & 0xFFFF); }
    [DllImport("kernel32.dll")] static extern IntPtr GlobalAlloc(uint flags, UIntPtr size);
    [DllImport("kernel32.dll")] static extern IntPtr GlobalLock(IntPtr h);
    [DllImport("kernel32.dll")] static extern bool GlobalUnlock(IntPtr h);
    public static bool Front(IntPtr h) {
        if (GetForegroundWindow() == h) return true;
        uint mine = GetCurrentThreadId(), theirs = GetWindowThreadProcessId(GetForegroundWindow(), IntPtr.Zero);
        AttachThreadInput(mine, theirs, true);
        SetForegroundWindow(h); BringWindowToTop(h);
        AttachThreadInput(mine, theirs, false);
        return GetForegroundWindow() == h;
    }
    // What Explorer sends when files are dropped: a DROPFILES and the names.
    public static bool Drop(IntPtr h, string[] files) {
        var names = System.Text.Encoding.Unicode.GetBytes(string.Join("\0", files) + "\0\0");
        var memory = GlobalAlloc(0x42, (UIntPtr)(20 + names.Length));
        var at = GlobalLock(memory);
        Marshal.WriteInt32(at, 0, 20); Marshal.WriteInt32(at, 16, 1);
        Marshal.Copy(names, 0, at + 20, names.Length);
        GlobalUnlock(memory);
        return PostMessage(h, 0x233, memory, IntPtr.Zero);
    }
}
'@
Add-Type @'
using System;
using System.Reflection;
using System.Runtime.InteropServices;
public static class Acc {
    [DllImport("oleacc.dll")] static extern int AccessibleObjectFromWindow(IntPtr h, uint id, ref Guid iid, [MarshalAs(UnmanagedType.IDispatch)] out object found);
    static object Get(object from, string what, params object[] args) { return from.GetType().InvokeMember(what, BindingFlags.GetProperty, null, from, args); }
    // The names of what is in a control; with a mask, only of what has that state.
    public static string[] Names(IntPtr h, int state) {
        var iid = new Guid("00020400-0000-0000-C000-000000000046"); object root;
        if (AccessibleObjectFromWindow(h, 0xFFFFFFFC, ref iid, out root) != 0) return new string[0];
        var names = new System.Collections.Generic.List<string>();
        int count = (int)Get(root, "accChildCount");
        for (int i = 1; i <= count; i++)
            if (state == 0 || ((int)Get(root, "accState", i) & state) != 0) names.Add((string)Get(root, "accName", i) ?? "");
        return names.ToArray();
    }
    // The rows of a list with all of their columns. Its last part is the header.
    public static string[] Rows(IntPtr h) {
        var iid = new Guid("00020400-0000-0000-C000-000000000046"); object root;
        if (AccessibleObjectFromWindow(h, 0xFFFFFFFC, ref iid, out root) != 0) return new string[0];
        var rows = new System.Collections.Generic.List<string>();
        int count = Math.Min(200, (int)Get(root, "accChildCount") - 1);
        for (int i = 1; i <= count; i++) {
            // A list of one column has no description.
            string more = ""; try { more = (string)Get(root, "accDescription", i) ?? ""; } catch (COMException) { } catch (TargetInvocationException) { }
            rows.Add(((string)Get(root, "accName", i) ?? "") + " | " + more);
        }
        return rows.ToArray();
    }
    // Where the entry with this number is on the screen: left, top, width, height.
    public static int[] Place(IntPtr h, int number) {
        var iid = new Guid("00020400-0000-0000-C000-000000000046"); object root;
        if (AccessibleObjectFromWindow(h, 0xFFFFFFFC, ref iid, out root) != 0) return null;
        var args = new object[] { 0, 0, 0, 0, number }; var by = new ParameterModifier(5);
        for (int i = 0; i < 4; i++) by[i] = true;
        root.GetType().InvokeMember("accLocation", BindingFlags.InvokeMethod, null, root, args, new[] { by }, null, null);
        return new[] { (int)args[0], (int)args[1], (int)args[2], (int)args[3] };
    }
}
'@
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
        return List(menu);
    }
    [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr h, int id);
    // Whether a box in a dialog is checked.
    public static bool On(IntPtr dialog, int id) { return SendMessageW(GetDlgItem(dialog, id), 0xF0, IntPtr.Zero, IntPtr.Zero) == (IntPtr)1; }
    [DllImport("user32.dll")] public static extern IntPtr SendMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
    // The entries of a menu that is open, whose window this is.
    public static string[] Open(IntPtr window) { return List(SendMessageW(window, 0x1E1, IntPtr.Zero, IntPtr.Zero)); }
    static string[] List(IntPtr menu) {
        var all = new string[Math.Max(0, GetMenuItemCount(menu))];
        for (int i = 0; i < all.Length; i++) all[i] = ((GetMenuState(menu, (uint)i, 0x400) & 8) != 0 && GetSubMenu(menu, i) == IntPtr.Zero ? "*" : "") + Name(menu, i);
        return all;
    }
    static string Name(IntPtr menu, int at) { var text = new StringBuilder(200); GetMenuStringW(menu, (uint)at, text, 200, 0x400); return text.ToString().Replace("&&", "\u0001").Replace("&", "").Replace("\u0001", "&"); }
}
'@
# These take the keyboard, the mouse and the screen.
if (-not $env:OXIED_TEST_ROOT) { throw 'This runs in the virtual machine only: use run-vm.ps1' }
$failures = 0
function Check($name, $ok, $detail) {
    if ($ok) { Write-Host "PASS $name" } else { Write-Host "FAIL $name : $detail"; $script:failures++ }
}
# Waits until the test holds; says whether it did.
function WaitFor([scriptblock]$test, [int]$ms = 5000) {
    $sw = [Diagnostics.Stopwatch]::StartNew()
    do { if (& $test) { return $true }; Start-Sleep -Milliseconds 25 } while ($sw.ElapsedMilliseconds -lt $ms)
    $false
}

# Settings and session of the tests, never those of the user.
$TestData = Join-Path $Root 'data'
# Starts the program and waits for its window. ArgumentList quotes the paths.
# Every start is the first one, unless -Keep leaves the session of the last.
# With -Stage it ends by itself at a point named in the program.
function Start-Program([string[]]$paths, [switch]$Keep, [string]$Stage) {
    if (-not $Keep) { Remove-Item $TestData -Recurse -Force -ErrorAction SilentlyContinue }
    [void][IO.Directory]::CreateDirectory($TestData)
    $info = [Diagnostics.ProcessStartInfo]::new($Exe); $info.UseShellExecute = $false
    $info.Environment['LOCALAPPDATA'] = $info.Environment['APPDATA'] = $TestData
    if ($Stage) { $info.Environment['OXIED_STAGE'] = $Stage }
    foreach ($path in $paths) { $info.ArgumentList.Add($path) }
    [Diagnostics.Process]::Start($info)
}
# Finds the parts of the window of $p.
function Use-Window {
    $script:main = $script:p.MainWindowHandle
    $script:tabStrip = [W]::FindWindowEx($main, 0, 'SysTabControl32', 0)
    $script:statusBar = [W]::FindWindowEx($main, 0, 'msctls_statusbar32', 0)
    $script:hexView = [W]::FindNamed($main, 0, 'OxiedViewport', 'Hex view')
    $script:editor = $script:textView = [W]::FindNamed($main, 0, 'OxiedViewport', 'Text view')
}
function Launch([string[]]$paths, [switch]$Keep, [string]$Stage) {
    $script:p = Start-Program $paths -Keep:$Keep -Stage $Stage
    if (-not (WaitFor { $script:p.Refresh(); $script:p.HasExited -or $script:p.MainWindowHandle -ne 0 } 10000) -or $p.HasExited) { throw 'no window' }
    Use-Window
}
# Closes it as a user would; the exit code, or 'killed'.
function Quit {
    [void][W]::PostMessage($script:main, 0x10, 0, 0)
    if ($script:p.WaitForExit(5000)) { return $script:p.ExitCode }
    $script:p.Kill(); $script:p.WaitForExit(); 'killed'
}

function Status { , [Acc]::Names($statusBar, 0) }
function TabNames { , [Acc]::Names($tabStrip, 0) }
function ActiveTab { [Acc]::Names($tabStrip, 2) }   # STATE_SYSTEM_SELECTED
# Not MainWindowTitle: .NET can take the shadow of a tooltip for the main window.
function Title { [W]::TextOf($script:main) }
# Waits until the file in the active tab is there, or could not be opened.
function WaitOpened([string]$name) { WaitFor { (Title) -eq "$name - Oxied" -and "$(Status)" -notmatch '^(Opening|$)' } }

# Real key presses, which go to the window in front.
function Chord([int[]]$mods, [int]$key) {
    if (-not (WaitFor { [W]::Front($script:main) } 2000)) { throw 'not in front: input not sent' }
    Start-Sleep -Milliseconds 100
    foreach ($m in $mods) { [W]::keybd_event($m, 0, 0, [UIntPtr]::Zero) }
    [W]::keybd_event($key, 0, 0, [UIntPtr]::Zero)
    [W]::keybd_event($key, 0, 2, [UIntPtr]::Zero)
    foreach ($m in $mods) { [W]::keybd_event($m, 0, 2, [UIntPtr]::Zero) }
    Start-Sleep -Milliseconds 100
}

# Types text into the window in front, which has to be the program's.
function Keys([string]$text) {
    if (-not (WaitFor { [W]::Front($script:main) } 2000)) { throw 'not in front: input not sent' }
    Start-Sleep -Milliseconds 50
    [Windows.Forms.SendKeys]::SendWait(($text -replace '[+^%~(){}\[\]]', '{$0}')); Start-Sleep -Milliseconds 100
}
# Chooses from the menu, by its number; the menu itself is as Windows makes it.
function Choose([int]$id) { [void][W]::PostMessage($main, 0x111, $id, 0); Start-Sleep -Milliseconds 150 }
# Chooses from the menu with the keyboard only, by the names of the entries,
# as in 'Text/Line Operations/Join Lines'.
function Menu([string]$path) {
    if (-not (WaitFor { [W]::Front($script:main) } 2000)) { throw 'not in front: input not sent' }
    $parts = $path -split '/'; $letter = @{ File = 'f'; Edit = 'e'; Text = 'x'; Selection = 'i'; Search = 's'; View = 'v'; Tools = 'o'; Encoding = 'n'; Language = 'l'; Settings = 't'; Window = 'w' }[$parts[0]]
    $keys = "%$letter"; $at = $parts[0]
    foreach ($part in $parts[1..($parts.Count - 1)]) {
        $all = @([M]::Items($script:main, $at) -replace '\t.*' -replace '^\*' -ne ''); $place = [array]::IndexOf($all, $part)
        if ($place -lt 0) { throw "no '$part' in the menu $at" }
        $at += "/$part"; if ($place) { $keys += "{DOWN $place}" }
        $keys += if ($at -eq $path) { '{ENTER}' } else { '{RIGHT}' }
    }
    [Windows.Forms.SendKeys]::SendWait($keys); Start-Sleep -Milliseconds 200
}
# Changes settings in their window with these keys, such as '%s' for a box to
# check, and confirms them.
function Options([string]$keys) {
    Menu 'Settings/Settings…'; if (-not (WaitFor { (Box 'Settings') -ne 0 })) { throw 'no settings' }
    BoxKeys (Box 'Settings') $keys; BoxKeys (Box 'Settings') '{ENTER}'
    if (-not (WaitFor { (Box 'Settings') -eq 0 })) { throw "the settings stay: $(BoxText (Box 'Settings'))" }
}
# Keys as SendKeys writes them, for the dialog or panel with this title.
function Box([string]$title, [string]$class = '#32770') { [W]::FindNamed(0, 0, $class, $title) }
function BoxKeys($box, [string]$keys) {
    if ($box -eq 0 -or -not (WaitFor { [W]::Front($box) } 2000)) { throw 'the dialog is not in front: input not sent' }
    Start-Sleep -Milliseconds 100; [Windows.Forms.SendKeys]::SendWait($keys); Start-Sleep -Milliseconds 150
}
function BoxText($box) { (([Windows.Automation.AutomationElement]::FromHandle($box).FindAll('Children', [Windows.Automation.Condition]::TrueCondition)) | ForEach-Object { $_.Current.Name }) -join ' | ' }
# A panel by what its title starts with, once it can be seen.
function PanelOf([string]$title, [int]$ms = 5000) {
    $script:panel = 0
    [void](WaitFor {
        $at = 0
        while (($at = [W]::FindWindowEx(0, $at, 'OxiedPanel', 0)) -ne 0) { if ([W]::IsWindowVisible($at) -and [Windows.Automation.AutomationElement]::FromHandle($at).Current.Name.StartsWith($title)) { $script:panel = $at; return $true } }
        $false
    } $ms); $script:panel
}
function PanelTitle($panel) { [Windows.Automation.AutomationElement]::FromHandle($panel).Current.Name }
# Its rows, all of their columns.
function PanelRows($panel) { [Acc]::Rows([W]::FindWindowEx($panel, 0, 'SysListView32', 0)) }
# Whether the active file has this text now.
function Has([string]$want, [int]$ms = 4000) { WaitFor { ($script:seen = Everything) -ceq $want } $ms }
# Whether the program asks something; and the answer to it, y or n.
function Asked([int]$ms = 5000) { WaitFor { $w = [W]::GetForegroundWindow(); $w -ne $script:main -and $w -ne 0 -and [W]::FindWindowEx(0, 0, '#32770', 0) -ne 0 -and -not [W]::IsWindowEnabled($script:main) } $ms }
function Answer([string]$key) {
    if (-not (Asked)) { throw 'nothing was asked' }
    Start-Sleep -Milliseconds 300; $vk = [byte][char]$key.ToUpper(); $box = [W]::GetLastActivePopup($script:main)
    if ([W]::GetForegroundWindow() -ne $box) {
        # Something of Windows, such as the list of languages, can be in front.
        Write-Host "INFO in front of the question: $([Windows.Automation.AutomationElement]::FromHandle([W]::GetForegroundWindow()).Current.ClassName)"
        if (-not (WaitFor { [W]::Front($box) } 3000)) { throw 'the question does not come to the front' }
        Start-Sleep -Milliseconds 200
    }
    [W]::keybd_event($vk, 0, 0, [UIntPtr]::Zero); [W]::keybd_event($vk, 0, 2, [UIntPtr]::Zero)
    # A window that is gone, as after the question of the exit, is not enabled.
    if (-not (WaitFor { [W]::IsWindowEnabled($script:main) -or $script:p.HasExited })) { (Picture 'answer-failed').Dispose(); throw "the question '$(Question)' is still there; in front: $([W]::GetForegroundWindow() -eq $box); language $('{0:X}' -f [W]::Language($script:textView))" }
    Start-Sleep -Milliseconds 100
}
# Presses a key in the box in front, and waits until it is gone.
function Dismiss([int]$key) {
    $box = [W]::GetLastActivePopup($script:main); [void](WaitFor { [W]::Front($box) } 3000); Start-Sleep -Milliseconds 200
    [W]::keybd_event($key, 0, 0, [UIntPtr]::Zero); [W]::keybd_event($key, 0, 2, [UIntPtr]::Zero)
    if (-not (WaitFor { [W]::IsWindowEnabled($script:main) })) { throw 'the message is still there' }
    Start-Sleep -Milliseconds 100
}
# Types a path into a dialog of Windows for files, and confirms it.
function TypePath([string]$path) {
    if (-not (Asked)) { throw 'no dialog for files' }
    Start-Sleep -Milliseconds 700
    [Windows.Forms.SendKeys]::SendWait(($path -replace '[+^%~(){}\[\]]', '{$0}') + '{ENTER}'); Start-Sleep -Milliseconds 300
}
# The text of the question that is asked now.
function Question {
    $box = [W]::GetLastActivePopup($script:main); $all = [Windows.Automation.AutomationElement]::FromHandle($box).FindAll('Children', [Windows.Automation.Condition]::TrueCondition)
    ($all | ForEach-Object { $_.Current.Name }) -join ' | '
}
# All of the active file, through the clipboard: text, or the digits of the hex
# view. The caret and the selection change.
function Everything {
    [Windows.Forms.Clipboard]::Clear(); Chord 0x11 0x41; Chord 0x11 0x43
    [void](WaitFor { [Windows.Forms.Clipboard]::ContainsText() } 3000); [Windows.Forms.Clipboard]::GetText()
}

# What a view offers to screen readers. `Pattern $hexView` and so on.
function Pattern($view) { [Windows.Automation.AutomationElement]::FromHandle($view).GetCurrentPattern([Windows.Automation.TextPattern]::Pattern) }
function ViewText($view) { (Pattern $view).DocumentRange.GetText(-1) }
# The unit at the caret: Character, Word or Line. A byte counts as a character.
function AtCaret($view, [string]$unit = 'Character') {
    $range = (Pattern $view).GetSelection()[0]
    $range.ExpandToEnclosingUnit([Windows.Automation.Text.TextUnit]::$unit)
    $range.GetText(-1)
}
function Selected($view) { (Pattern $view).GetSelection()[0].GetText(-1) }
# The bytes that the hex view shows, as text, from an offset on.
function BytesAt([long]$offset, [int]$count) {
    $bytes = @{}
    foreach ($line in (ViewText $hexView) -split "`n") {
        if ($line -notmatch '^([0-9A-F]{8,}): (.*)$') { continue }
        $at = [Convert]::ToInt64($Matches[1], 16)
        # A comma as a character looks like the separator, so take the digits.
        foreach ($m in [regex]::Matches($Matches[2], '([0-9A-F]{2})(?: .)?(?:, |$)')) { $bytes[$at++] = [char][Convert]::ToInt32($m.Groups[1].Value, 16) }
    }
    -join (0..($count - 1) | ForEach-Object { $bytes[$offset + $_] })
}
# Types into "Go to" and presses Enter.
function GoTo([string]$place) {
    Chord 0x11 0x47
    if (-not (WaitFor { [W]::GetForegroundWindow() -ne $script:main })) { throw 'no dialog' }
    [Windows.Forms.SendKeys]::SendWait(($place -replace '[+^%~(){}\[\]]', '{$0}') + '{ENTER}')
}
# A click in a view, in pixels from its corner; or a turn of the wheel there.
function Mouse($view, [int]$x, [int]$y, [int]$wheel = 0) {
    if (-not (WaitFor { [W]::Front($script:main) } 2000)) { throw 'not in front: input not sent' }
    [void][W]::SetThreadDpiAwarenessContext(-4)
    $r = [W+RECT]::new(); [void][W]::GetWindowRect($view, [ref]$r)
    [void][W]::SetCursorPos($r.L + $x, $r.T + $y); Start-Sleep -Milliseconds 50
    if ($wheel) { [W]::mouse_event(0x800, 0, 0, $wheel, [UIntPtr]::Zero) }
    else { [W]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero); [W]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero) }
    Start-Sleep -Milliseconds 100
}

# The middle of a tab on the screen, counted from 0.
function TabPlace([int]$index) {
    [void][W]::SetThreadDpiAwarenessContext(-4)
    $place = [Acc]::Place($script:tabStrip, $index + 1); [int]($place[0] + $place[2] / 2), [int]($place[1] + $place[3] / 2)
}
# Opens the menu of a tab with the mouse, and gives its window.
function TabMenu([int]$index) {
    if (-not (WaitFor { [W]::Front($script:main) } 2000)) { throw 'not in front: input not sent' }
    $x, $y = TabPlace $index; [void][W]::SetCursorPos($x, $y); Start-Sleep -Milliseconds 80
    [W]::mouse_event(8, 0, 0, 0, [UIntPtr]::Zero); [W]::mouse_event(16, 0, 0, 0, [UIntPtr]::Zero)
    if (-not (WaitFor { $script:popup = [W]::FindWindowEx(0, 0, '#32768', 0); $popup -ne 0 -and [W]::IsWindowVisible($popup) } 3000)) { throw 'no menu for the tab' }
    Start-Sleep -Milliseconds 200; $script:popup
}
# Pulls a tab by the mouse to the middle of another one, or beside it.
function PullTab([int]$from, [int]$to, [int]$beside = 0) {
    if (-not (WaitFor { [W]::Front($script:main) } 2000)) { throw 'not in front: input not sent' }
    $x, $y = TabPlace $from; $end = (TabPlace $to)[0] + $beside
    [void][W]::SetCursorPos($x, $y); Start-Sleep -Milliseconds 80; [W]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 80
    foreach ($step in 1..12) { [void][W]::SetCursorPos($x + ($end - $x) * $step / 12, $y); Start-Sleep -Milliseconds 20 }
    [W]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 150
}

# Pixels that change when everything is painted anew: there should be none, as
# scrolling only moves what is there. The caret must be out of sight.
function Leftovers([string]$name) {
    Start-Sleep -Milliseconds 200
    $a = Picture "$name-moved"; [void][W]::RedrawWindow($script:main, 0, 0, 0x185); Start-Sleep -Milliseconds 300; $b = Picture "$name-anew"
    $size = [Drawing.Rectangle]::new(0, 0, $a.Width, $a.Height); $bytes = foreach ($image in $a, $b) {
        $data = $image.LockBits($size, 'ReadOnly', 'Format32bppRgb'); $all = [byte[]]::new($data.Stride * $data.Height)
        [Runtime.InteropServices.Marshal]::Copy($data.Scan0, $all, 0, $all.Length); $image.UnlockBits($data); $image.Dispose(); , $all
    }
    $count = 0; for ($i = 0; $i -lt $bytes[0].Length; $i += 4) { if ($bytes[0][$i] -ne $bytes[1][$i] -or $bytes[0][$i + 1] -ne $bytes[1][$i + 1]) { $count++ } }
    $count
}

# A picture of the window, or of another one, in $TestOut.
function Picture([string]$name, $window = $script:main) {
    [void][IO.Directory]::CreateDirectory($TestOut)
    [void][W]::SetThreadDpiAwarenessContext(-4)
    $r = [W+RECT]::new(); [void][W]::GetWindowRect($window, [ref]$r)
    $image = [Drawing.Bitmap]::new($r.R - $r.L, $r.B - $r.T); $g = [Drawing.Graphics]::FromImage($image)
    $dc = $g.GetHdc(); [void][W]::PrintWindow($window, $dc, 2); $g.ReleaseHdc($dc); $g.Dispose()
    $image.Save((Join-Path $TestOut "$name.png")); $image
}
