# M7: what screen readers get, the keyboard, a contrast theme, the status bar,
# several files at once, and "Open with" of Explorer.
param([Parameter(Mandatory)][string]$Exe, [string]$Root)
. (Join-Path $PSScriptRoot 'guard.ps1')
if (-not $Root) { $Root = $TestWork }
Assert-TestPath $Root
. (Join-Path $PSScriptRoot 'common.ps1')
$fx = Join-Path $Root 'access-fixture'
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue; [void][IO.Directory]::CreateDirectory($fx)
$Ctrl = 0x11; $Shift = 0x10; $HomeKey = 0x24; $End = 0x23
function State { "'$((Status) -join '|')'" }
Add-Type -ReferencedAssemblies ([Drawing.Bitmap].Assembly.Location), ([Drawing.Color].Assembly.Location) @'
using System; using System.Drawing; using System.Runtime.InteropServices;
public static class Px {
    static int[] All(Bitmap b) { var d = b.LockBits(new Rectangle(0, 0, b.Width, b.Height), System.Drawing.Imaging.ImageLockMode.ReadOnly, System.Drawing.Imaging.PixelFormat.Format32bppRgb); var a = new int[b.Width * b.Height]; Marshal.Copy(d.Scan0, a, 0, a.Length); b.UnlockBits(d); return a; }
    // Pixels of about this color.
    public static int Near(Bitmap b, int c, int most) { int n = 0; foreach (int p in All(b)) if (Math.Abs((p >> 16 & 255) - (c >> 16 & 255)) + Math.Abs((p >> 8 & 255) - (c >> 8 & 255)) + Math.Abs((p & 255) - (c & 255)) <= most) n++; return n; }
    // Pixels that are not gray.
    public static int Colored(Bitmap b) { int n = 0; foreach (int p in All(b)) { int r = p >> 16 & 255, g = p >> 8 & 255, l = p & 255; if (Math.Max(r, Math.Max(g, l)) - Math.Min(r, Math.Min(g, l)) > 40) n++; } return n; }
}
'@
Add-Type 'using System; using System.Runtime.InteropServices; public static class Hc { [StructLayout(LayoutKind.Sequential)] struct H { public int size, flags; public IntPtr scheme; }
  [DllImport("user32.dll", EntryPoint = "SystemParametersInfoW")] static extern bool Spi(uint a, int s, ref H h, uint f); [DllImport("user32.dll")] public static extern int GetSysColor(int i);
  public static int Flags() { var h = new H { size = Marshal.SizeOf<H>() }; Spi(0x42, h.size, ref h, 0); return h.flags; }
  public static void Set(int flags) { var h = new H { size = Marshal.SizeOf<H>() }; Spi(0x42, h.size, ref h, 0); h.flags = flags; Spi(0x43, h.size, ref h, 2); } }'
$old = [Hc]::Flags(); $apps = 'HKCU:\Software\Classes\Applications\ox.exe'
function Element($h) { [Windows.Automation.AutomationElement]::FromHandle($h) }
# Clicks on a part of the status bar, and says which menu opened.
function PartMenu([int]$part) {
    $place = [Acc]::Place($statusBar, $part + 1); [void][W]::SetThreadDpiAwarenessContext(-4); [void][W]::Front($main); [void][W]::SetCursorPos($place[0] + 12, $place[1] + [int]($place[3] / 2)); Start-Sleep -Milliseconds 80
    [W]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero); [W]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
}
function Popup { WaitFor { $h = [W]::FindWindowEx(0, 0, '#32768', 0); $h -ne 0 -and [W]::IsWindowVisible($h) } 3000 }
try {
    $a = "$fx\a.txt"; $b = "$fx\b.toml"; $c = "$fx\c.bin"; [IO.File]::WriteAllText($a, "first line`n`tsecond line`n"); [IO.File]::WriteAllText($b, "key = 1`n"); [IO.File]::WriteAllBytes($c, [byte[]](0..99))
    Launch $a, $b, $c; Check 'several files open in tabs' (WaitFor { (TabNames).Count -eq 3 -and "$(Status)" -notmatch 'Opening' }) "$(TabNames)"
    foreach ($i in 1..3) { if ((Title) -notmatch 'a.txt') { Chord $Ctrl 0x09; Start-Sleep -Milliseconds 200 } }
    $q = Start-Process $Exe "`"$fx\a.txt`"" -PassThru -Environment @{ LOCALAPPDATA = $TestData; APPDATA = $TestData }; Check 'a second start uses this window' ($q.WaitForExit(5000) -and (WaitFor { (TabNames).Count -eq 3 -and (Title) -match 'a.txt' })) "exit=$($q.HasExited) $(TabNames) # $(Title)"
    # Screen readers.
    Check 'the views have names and are documents' ((Element $textView).Current.Name -eq 'Text view' -and (Element $hexView).Current.Name -eq 'Hex view' -and (Element $textView).Current.ControlType -eq [Windows.Automation.ControlType]::Document) "$((Element $textView).Current.ControlType.ProgrammaticName)"
    Check 'the text can be read' ((ViewText $textView) -match 'first line') (ViewText $textView)
    Chord $Ctrl $HomeKey; Chord $Ctrl, $Shift 0x27; Check 'and what is selected' (WaitFor { (Selected $textView) -eq 'first ' }) (Selected $textView)
    Check 'the focus is on the text' ((WaitFor { [Windows.Automation.AutomationElement]::FocusedElement.Current.Name -eq 'Text view' })) ([Windows.Automation.AutomationElement]::FocusedElement.Current.Name)
    Chord $Ctrl 0x46; [void](WaitFor { (Box 'Find and Replace') -ne 0 }); $all = (Element (Box 'Find and Replace')).FindAll('Descendants', [Windows.Automation.Condition]::TrueCondition)
    $bad = @($all | Where-Object { $_.Current.IsKeyboardFocusable -and -not $_.Current.Name }); Check 'every field of a dialog has a name' ($all.Count -gt 10 -and $bad.Count -eq 0) "$($bad.Count) of $($all.Count)"
    BoxKeys (Box 'Find and Replace') '{ESC}'
    # The status bar.
    Chord $Ctrl $HomeKey; Chord @() 0x28; Chord @() 0x27; Check 'the status bar has line and column' (WaitFor { (Status)[2] -match '^Line 2, column 5, offset 12' }) (State)
    Check 'and the view' ((Status)[8] -eq 'Text') (State)
    PartMenu 8; Check 'a click on it opens the menu for views' (Popup) (State); [Windows.Forms.SendKeys]::SendWait('h'); Check 'which changes it' (WaitFor { (Status)[8] -eq 'Hex' }) (State)
    PartMenu 7; Check 'a click on OVR or INS changes that' (WaitFor { (Status)[7] -eq 'INS' }) (State); PartMenu 7; Chord @() 0x76
    PartMenu 4; Check 'a click on the encoding opens its menu' (Popup) (State); (Picture 'access-encoding' ([W]::FindWindowEx(0, 0, '#32768', 0))).Dispose(); [Windows.Forms.SendKeys]::SendWait('{ESC}{ESC}')
    PartMenu 2; Check 'a click on the offset asks where to go' (WaitFor { (Box 'Go to') -ne 0 }) (State); BoxKeys (Box 'Go to') '{ESC}'

    # Explorer, only when asked for.
    Check 'nothing is in the registry before that' (-not (Test-Path $apps)) ''; Options '%o'
    $command = (Get-ItemProperty "$apps\shell\open\command" -ErrorAction Ignore).'(default)'; Check '"Open with" has the program' ($command -eq "`"$Exe`" `"%1`"" -and (Test-Path -LiteralPath 'HKCU:\Software\Classes\*\OpenWithList\ox.exe')) "$command"
    Menu 'Settings/Settings…'; [void](WaitFor { (Box 'Settings') -ne 0 }); Check 'and its box is checked' ([M]::On((Box 'Settings'), 123)) ''; BoxKeys (Box 'Settings') '{ESC}'
    Options '%o'; Check 'it can be taken away without a trace' (-not (Test-Path $apps) -and -not (Test-Path -LiteralPath 'HKCU:\Software\Classes\*\OpenWithList\ox.exe')) ''

    # A contrast theme, also while the program runs.
    [Hc]::Set($old -bor 1); [void](WaitFor { [Hc]::Flags() -band 1 }); Start-Sleep 2; [void][W]::Front($main); foreach ($i in 1..3) { if ((Title) -notmatch 'b.toml') { Chord $Ctrl 0x09; Start-Sleep -Milliseconds 200 } }
    Chord $Ctrl $HomeKey; Chord $Shift $End; Start-Sleep -Milliseconds 500; $image = Picture 'access-contrast' $textView
    function Sys([int]$i) { $v = [Hc]::GetSysColor($i); (($v -band 255) -shl 16) -bor ($v -band 0xFF00) -bor ($v -shr 16 -band 255) }
    $ground = [Px]::Near($image, (Sys 5), 6); $marked = [Px]::Near($image, (Sys 13), 6); $own = [Px]::Near($image, 0x953800, 24) + [Px]::Near($image, 0xFFA657, 24); $size = $image.Width * $image.Height; $image.Dispose()
    Check 'a contrast theme has only colors of Windows' ($ground -gt 0.8 * $size -and $marked -gt 200 -and $own -eq 0) "ground $ground of $size, selected $marked, own $own"
    Chord $Ctrl 0x46; [void](WaitFor { (Box 'Find and Replace') -ne 0 }); Start-Sleep -Milliseconds 300; (Picture 'access-contrast-find' (Box 'Find and Replace')).Dispose(); BoxKeys (Box 'Find and Replace') '{ESC}'; (Picture 'access-contrast-main').Dispose()
    [Hc]::Set($old); Start-Sleep 2; Chord $Ctrl $End; Check 'and it goes back' (WaitFor { $i = Picture 'access-after' $textView; $n = [Px]::Near($i, 0xECECEC, 6) + [Px]::Near($i, 0x141718, 6); $i.Dispose(); $n -gt 0.8 * $size }) ''
    $q = Start-Process $Exe '--no-session' -PassThru -Environment @{ LOCALAPPDATA = "$fx\other"; APPDATA = "$fx\other" }; [void]$q.WaitForInputIdle(5000); if (-not $q.HasExited) { $q.Kill() }
    $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"
} catch { Check 'the script ran to its end' $false "$_ at line $($_.InvocationInfo.ScriptLineNumber)"; try { (Picture 'access-failed').Dispose() } catch {} }
finally { [Hc]::Set($old); Remove-Item $apps -Recurse -Force -ErrorAction Ignore; if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() } }
Remove-Item $fx, $TestData -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "$failures failure(s)"
exit $failures
