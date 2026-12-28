# M7: other scalings of the screen, also while the program runs. The scaling of
# the machine is changed and put back.
param([Parameter(Mandatory)][string]$Exe, [string]$Root)
. (Join-Path $PSScriptRoot 'guard.ps1')
if (-not $Root) { $Root = $TestWork }
Assert-TestPath $Root
. (Join-Path $PSScriptRoot 'common.ps1')
$fx = Join-Path $Root 'dpi-fixture'
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue; [void][IO.Directory]::CreateDirectory($fx)
$Ctrl = 0x11; $Shift = 0x10; $HomeKey = 0x24; $End = 0x23
function State { "'$((Status) -join '|')'" }
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class Dpi {
    [DllImport("user32.dll")] static extern int GetDisplayConfigBufferSizes(uint f, out uint p, out uint m);
    [DllImport("user32.dll")] static extern int QueryDisplayConfig(uint f, ref uint p, byte[] paths, ref uint m, byte[] modes, IntPtr t);
    [DllImport("user32.dll")] static extern int DisplayConfigGetDeviceInfo(byte[] p);
    [DllImport("user32.dll")] static extern int DisplayConfigSetDeviceInfo(byte[] p);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
    static byte[] Packet(int type, int size) {
        uint p, m; GetDisplayConfigBufferSizes(2, out p, out m); var paths = new byte[p * 72]; var modes = new byte[m * 64];
        if (QueryDisplayConfig(2, ref p, paths, ref m, modes, IntPtr.Zero) != 0) throw new Exception("no display");
        var r = new byte[size]; BitConverter.GetBytes(type).CopyTo(r, 0); BitConverter.GetBytes(size).CopyTo(r, 4); Array.Copy(paths, 0, r, 8, 12); return r;
    }
    // The least, present and highest step, counted from what Windows recommends.
    public static int[] Steps() { var r = Packet(-3, 32); int e = DisplayConfigGetDeviceInfo(r); if (e != 0) throw new Exception("get " + e); return new[] { BitConverter.ToInt32(r, 20), BitConverter.ToInt32(r, 24), BitConverter.ToInt32(r, 28) }; }
    public static void Set(int step) { var r = Packet(-4, 24); BitConverter.GetBytes(step).CopyTo(r, 20); int e = DisplayConfigSetDeviceInfo(r); if (e != 0) throw new Exception("set " + e); }
}
'@
function Rects([int]$line) { $range = (Pattern $textView).GetVisibleRanges()[$line]; $range.GetBoundingRectangles()[0] }
# Where a text is on the screen, by the screen reader's interface.
function Place([string]$text) { $range = (Pattern $textView).DocumentRange.FindText($text, $false, $false); $range.GetBoundingRectangles()[0] }
$before = [Dpi]::Steps(); Write-Host "INFO steps $before"
try {
    $text = "$fx\text.txt"; [IO.File]::WriteAllText($text, "first line`nsecond line with target in it`nthird`n"); Launch $text; [void](WaitOpened 'text.txt')
    [void][W]::SetThreadDpiAwarenessContext(-4); $base = [Dpi]::GetDpiForWindow($main); $first = Place 'target'; Write-Host "INFO $base dpi, 'target' at $first"
    foreach ($step in ($before[1] + 1), ($before[1] + 2)) {
        if ($step -gt $before[2]) { Write-Host "INFO no step $step on this screen"; continue }
        [Dpi]::Set($step); [void](WaitFor { [Dpi]::GetDpiForWindow($main) -ne $base }); Start-Sleep 1; [void][W]::SetThreadDpiAwarenessContext(-4); $dpi = [Dpi]::GetDpiForWindow($main); $now = Place 'target'
        $factor = $dpi / $base; Check "at $dpi dpi text grows with it" ([Math]::Abs($now.Height / $first.Height - $factor) -lt 0.08 -and [Math]::Abs($now.Width / $first.Width - $factor) -lt 0.05) "$first, then $now"
        [void][W]::Front($main); [void][W]::SetCursorPos([int]($now.X + 1), [int]($now.Y + $now.Height / 2)); Start-Sleep -Milliseconds 80; [W]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero); [W]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
        Check '  the mouse hits the right character' (WaitFor { (Status)[2] -match 'Line 2, column 18, ' }) (State)
        Chord @() 0x78; Start-Sleep -Milliseconds 400; (Picture "dpi-$dpi-split").Dispose(); Check '  both views show their bytes' ((BytesAt 0 5) -eq 'first' -and (ViewText $textView) -match 'third') (BytesAt 0 5); Chord @() 0x76
        Chord $Ctrl 0x46; [void](WaitFor { (Box 'Find and Replace') -ne 0 }); Start-Sleep -Milliseconds 300; (Picture "dpi-$dpi-find" (Box 'Find and Replace')).Dispose(); BoxKeys (Box 'Find and Replace') '{ESC}'
        [void](Quit); Launch $text; [void](WaitOpened 'text.txt'); [void][W]::SetThreadDpiAwarenessContext(-4); $new = Place 'target'; Check '  a new start looks the same' ([Math]::Abs($new.Height - $now.Height) -lt 1.5 -and [Math]::Abs($new.Width - $now.Width) -lt 1.5) "$now, then $new"
    }
    [Dpi]::Set($before[1]); Check 'back at the first scaling all is as it was' (WaitFor { $r = Place 'target'; [Dpi]::GetDpiForWindow($main) -eq $base -and [Math]::Abs($r.Height - $first.Height) -lt 1 -and [Math]::Abs($r.Width - $first.Width) -lt 1 }) "$first, then $(Place 'target')"
    $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"
} catch { Check 'the script ran to its end' $false "$_ at line $($_.InvocationInfo.ScriptLineNumber)"; try { (Picture 'dpi-failed').Dispose() } catch {} }
finally { [Dpi]::Set($before[1]); if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() } }
Remove-Item $fx, $TestData -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "$failures failure(s)"
exit $failures
