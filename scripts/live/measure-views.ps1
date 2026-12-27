# How fast the views scroll and jump, for section 5 of the plan. Run with a
# release build, on a real PC and not in a virtual machine. It shows a
# maximized window but takes neither the keyboard nor the mouse:
#   pwsh -File scripts\live\measure-views.ps1 [-Exe <path>] [-Seconds 5] [-Jumps 200]
# Turns of the wheel come faster than it can paint, so the paints per second
# are the most it can do. The files are warm: Windows has them in its cache.
param([string]$Exe, [string]$Root, [int]$Seconds = 5, [int]$Jumps = 200)
. (Join-Path $PSScriptRoot 'guard.ps1')
if (-not $Root) { $Root = $TestWork }
Assert-TestPath $Root
. (Join-Path $PSScriptRoot 'common.ps1')
& (Join-Path $PSScriptRoot 'make-fixtures.ps1') | Out-Null
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class M {
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int how);
    [DllImport("user32.dll")] public static extern IntPtr GetLastActivePopup(IntPtr h);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr SendDlgItemMessageW(IntPtr h, int id, uint m, IntPtr w, string l);
    // Keeps a view busy with the wheel: never more than a few turns ahead.
    [DllImport("user32.dll")] static extern IntPtr SendMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] static extern bool UpdateWindow(IntPtr h);
    [DllImport("user32.dll")] static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
    public static void Scroll(IntPtr h, double seconds) {
        var sw = System.Diagnostics.Stopwatch.StartNew();
        while (sw.Elapsed.TotalSeconds < seconds) {
            PostMessageW(h, 0x20A, (IntPtr)(-120 << 16), IntPtr.Zero);
            SendMessageW(h, 0, IntPtr.Zero, IntPtr.Zero);   // returns once it is done with that
            System.Threading.Thread.Sleep(0);
        }
    }
}
'@
if (-not $Exe) { $Exe = Join-Path $PSScriptRoot '..\..\dist\dev\ox.exe' }
$Exe = (Resolve-Path $Exe).Path
[void][IO.Directory]::CreateDirectory($Root)
$text = "$Root\measure-lines.txt"
[IO.File]::WriteAllText($text, (-join (1..200000 | ForEach-Object { "$_ let value = compute(index, `"some text`"); // a line of usual length for source code`n" })))
$log = "$Root\measure-timings.txt"
function Row([string]$what, [double[]]$all, [string]$more) {
    $s = @($all | Sort-Object); $at = { param($q) $s[[math]::Min($s.Count - 1, [int][math]::Ceiling($q * $s.Count) - 1)] }
    '{0,-30} median {1,6:n2} ms   95 % {2,6:n2} ms   worst {3,6:n2} ms   {4}' -f $what, (& $at .5), (& $at .95), $s[-1], $more
}
function Get-Times([string]$event) { @(Get-Content $log) -match "^$event " | ForEach-Object { [double][regex]::Match($_, 'ms=([\d.]+)').Groups[1].Value } }
function Open-Logged([string]$path) {
    Remove-Item $log -Force -ErrorAction SilentlyContinue
    $env:OXIED_TIMINGS = $log; Launch $path; $env:OXIED_TIMINGS = $null
    [void](WaitOpened (Split-Path $path -Leaf)); [void][M]::ShowWindow($main, 3); Start-Sleep -Milliseconds 700
}
function Reset-Log { [IO.File]::Open($log, 'Truncate', 'Write', 'ReadWrite').Close() }
function Measure-Scroll([string]$what, $view) {
    Reset-Log; [M]::Scroll($view, $Seconds); Start-Sleep -Milliseconds 200
    $paints = Get-Times 'paint'; Row $what $paints ('{0:n0} paints a second' -f ($paints.Count / $Seconds))
}
try {
    $r = [W+RECT]::new(); [void][W]::SetThreadDpiAwarenessContext(-4)
    Open-Logged $text
    [void][W]::GetWindowRect($textView, [ref]$r); "$(Get-Date -Format 'yyyy-MM-dd'), $((Get-CimInstance Win32_Processor).Name), a view of $($r.R - $r.L) x $($r.B - $r.T) pixels"
    Measure-Scroll 'Scrolling text' $textView
    [void][W]::PostMessage($main, 0x111, 111, 0); Start-Sleep -Milliseconds 300; Measure-Scroll 'Scrolling hex' $hexView
    [void][W]::PostMessage($main, 0x111, 112, 0); Start-Sleep -Milliseconds 300; Measure-Scroll 'Scrolling both (each paint)' $hexView
    $p.Refresh(); 'Private memory {0:n0} MB' -f ($p.PrivateMemorySize64 / 1MB); [void](Quit)
    Open-Logged "$TestFixtures\line.txt"
    if (WaitFor { (Get-Content $log) -match '^lines ' } 20000) { 'Counting lines: {0:n0} MB a second' -f (200MB / 1000 / (Get-Times 'lines')) }
    [void][W]::PostMessage($main, 0x111, 111, 0); Start-Sleep -Milliseconds 300; Reset-Log
    $random = [Random]::new(1)
    foreach ($i in 1..$Jumps) {
        [void][W]::PostMessage($main, 0x111, 107, 0)
        if (-not (WaitFor { $script:box = [M]::GetLastActivePopup($main); $box -ne $main } 2000)) { throw 'no dialog' }
        [void][M]::SendDlgItemMessageW($box, 100, 12, 0, "$($random.NextInt64(200MB))"); [void][W]::PostMessage($box, 0x111, 1, 0)
        if (-not (WaitFor { [M]::GetLastActivePopup($main) -eq $main } 2000)) { throw 'the dialog stays' }
    }
    Start-Sleep -Milliseconds 200
    $times = Get-Times 'visible'; Row 'A random jump, until painted' $times "$($times.Count) jumps"
    $reads = Get-Times 'read'; Row 'One page read' $reads "$($reads.Count) reads"
    $p.Refresh(); 'Private memory {0:n0} MB' -f ($p.PrivateMemorySize64 / 1MB)
    # Typing in the middle of the same line, with both views to be kept up to date.
    [void][W]::PostMessage($main, 0x111, 112, 0); Start-Sleep -Milliseconds 300
    [void][W]::PostMessage($textView, 0x102, 120, 0); Start-Sleep -Milliseconds 700; Reset-Log
    foreach ($i in 1..300) { [void][W]::PostMessage($textView, 0x102, 97 + $i % 26, 0); Start-Sleep -Milliseconds 15 }
    Start-Sleep -Milliseconds 200; $times = Get-Times 'visible'; Row 'A typed character, until painted' $times "$($times.Count) times"
    $p.Refresh(); 'Private memory {0:n0} MB' -f ($p.PrivateMemorySize64 / 1MB)
    $p.Kill(); $p.WaitForExit()   # it would ask about the changes
} finally {
    $env:OXIED_TIMINGS = $null
    if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() }
    Remove-Item $text, $log -Force -ErrorAction SilentlyContinue
}
