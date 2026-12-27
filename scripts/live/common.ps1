# Shared helpers for the live checks. Dot-source after guard.ps1.
# What the controls show is read as a screen reader does, through IAccessible:
# the UI Automation client of PowerShell 7 sees nothing inside these controls.
Add-Type -AssemblyName System.Drawing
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
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint flags);
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr c);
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
}
'@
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

# Starts the program and waits for its window. ArgumentList quotes the paths.
function Launch([string[]]$paths) {
    $info = [Diagnostics.ProcessStartInfo]::new($Exe); $info.UseShellExecute = $false
    foreach ($path in $paths) { $info.ArgumentList.Add($path) }
    $script:p = [Diagnostics.Process]::Start($info)
    if (-not (WaitFor { $script:p.Refresh(); $script:p.HasExited -or $script:p.MainWindowHandle -ne 0 } 10000) -or $p.HasExited) { throw 'no window' }
    $script:main = $script:p.MainWindowHandle
    $script:tabStrip = [W]::FindWindowEx($main, 0, 'SysTabControl32', 0)
    $script:statusBar = [W]::FindWindowEx($main, 0, 'msctls_statusbar32', 0)
    $script:editor = [W]::FindWindowEx($main, 0, 'OxiedViewport', 0)
}
# Closes it as a user would; the exit code, or 'killed'.
function Quit {
    [void]$script:p.CloseMainWindow()
    if ($script:p.WaitForExit(5000)) { return $script:p.ExitCode }
    $script:p.Kill(); $script:p.WaitForExit(); 'killed'
}

function Status { , [Acc]::Names($statusBar, 0) }
function TabNames { , [Acc]::Names($tabStrip, 0) }
function ActiveTab { [Acc]::Names($tabStrip, 2) }   # STATE_SYSTEM_SELECTED
function Title { $script:p.Refresh(); $script:p.MainWindowTitle }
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

# A picture of the window, in $TestOut.
function Picture([string]$name) {
    [void][IO.Directory]::CreateDirectory($TestOut)
    [void][W]::SetThreadDpiAwarenessContext(-4)
    $r = [W+RECT]::new(); [void][W]::GetWindowRect($script:main, [ref]$r)
    $image = [Drawing.Bitmap]::new($r.R - $r.L, $r.B - $r.T); $g = [Drawing.Graphics]::FromImage($image)
    $dc = $g.GetHdc(); [void][W]::PrintWindow($script:main, $dc, 2); $g.ReleaseHdc($dc); $g.Dispose()
    $image.Save((Join-Path $TestOut "$name.png")); $image
}
