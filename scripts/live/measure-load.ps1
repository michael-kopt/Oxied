# Large real data, for section 5 of the plan: first bytes, random jumps outside
# the caches, typing while another tab searches, 30 s of scrolling, ten tabs.
# For run-vm.ps1 -Names measure-load. The file has no holes, and as much of the
# disk as is free but for 6 GB, at most $Most. Windows drops what it has of it
# in memory when it is opened without buffers.
param([string]$Exe, [string]$Root, [long]$Most = 24GB, [int]$Opens = 10, [int]$Jumps = 200, [int]$Seconds = 30)
. (Join-Path $PSScriptRoot 'guard.ps1')
if (-not $Root) { $Root = $TestWork }
Assert-TestPath $Root
. (Join-Path $PSScriptRoot 'common.ps1')
$fx = "$Root\measure-load"; Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue; [void][IO.Directory]::CreateDirectory($fx); $log = "$fx\timings.txt"; $big = "$fx\real.bin"
Add-Type 'using System; using System.Runtime.InteropServices; public static class L { [DllImport("user32.dll")] public static extern IntPtr GetLastActivePopup(IntPtr h); [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int n);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr SendDlgItemMessageW(IntPtr h, int id, uint m, IntPtr w, string l); }'
function Row([string]$what, [double[]]$all, [string]$more) {
    $s = @($all | Sort-Object); if (-not $s) { return "$what : nothing measured" }; $at = { param($q) $s[[math]::Min($s.Count - 1, [int][math]::Ceiling($q * $s.Count) - 1)] }
    '{0,-34} median {1,7:n2} ms   95 % {2,7:n2} ms   worst {3,7:n2} ms   {4}' -f $what, (& $at .5), (& $at .95), $s[-1], $more
}
function Times([string]$event) { @(Get-Content $log) -match "^$event " | ForEach-Object { [double][regex]::Match($_, 'ms=([\d.]+)').Groups[1].Value } }
function Reset-Log { [IO.File]::Open($log, 'Truncate', 'Write', 'ReadWrite').Close() }
function Cold { [IO.FileStream]::new($big, 'Open', 'Read', 'ReadWrite, Delete', 4096, [IO.FileOptions]0x20000000).Close() }
function Jump([long]$to) {
    [void][W]::PostMessage($main, 0x111, 107, 0); if (-not (WaitFor { $script:box = [L]::GetLastActivePopup($main); $box -ne $main } 3000)) { throw 'no dialog' }
    [void][L]::SendDlgItemMessageW($box, 100, 12, 0, "$to"); [void][W]::PostMessage($box, 0x111, 1, 0); if (-not (WaitFor { [L]::GetLastActivePopup($main) -eq $main } 3000)) { throw 'the dialog stays' }
}
function Open-Timed([string[]]$paths) { Remove-Item $log -Force -ErrorAction SilentlyContinue; $env:OXIED_TIMINGS = $log; Launch $paths; $env:OXIED_TIMINGS = $null }
try {
    $free = [IO.DriveInfo]::new($Root).AvailableFreeSpace; $size = [long]([Math]::Floor([Math]::Min($Most, $free - 6GB) / 64MB) * 64MB); if ($size -lt 1GB) { throw "only $free bytes are free" }
    $block = [byte[]]::new(64MB); [Random]::new(1).NextBytes($block); $sw = [Diagnostics.Stopwatch]::StartNew(); $f = [IO.File]::Create($big)
    for ([long]$at = 0; $at -lt $size; $at += $block.Length) { [BitConverter]::GetBytes($at).CopyTo($block, 0); $f.Write($block) }; $f.Flush($true); $f.Close()
    "$(Get-Date -Format 'yyyy-MM-dd'), $((Get-CimInstance Win32_Processor).Name), $((Get-CimInstance Win32_VideoController).CurrentRefreshRate) Hz, a file of $($size / 1GB) GB without holes, written in $([int]$sw.Elapsed.TotalSeconds) s"

    # From an open window to the first bytes, nothing of the file in memory.
    $first = foreach ($i in 1..$Opens) {
        Open-Timed @(); [void](WaitFor { (Test-Path $log) -and (Get-Content $log) -match '^first_paint' }); Cold; Reset-Log
        $q = [Diagnostics.ProcessStartInfo]::new($Exe); $q.UseShellExecute = $false; $q.Environment['LOCALAPPDATA'] = $q.Environment['APPDATA'] = $TestData; $q.ArgumentList.Add($big); $q = [Diagnostics.Process]::Start($q)
        if (-not $q.WaitForExit(5000)) { $q.Kill(); throw 'the file opened in a window of its own' }; if (-not (WaitFor { (Get-Content $log) -match '^content ' })) { throw 'no content' }; (Times 'content')[0]; $p.Kill(); $p.WaitForExit()
    }
    Row 'First bytes in an open window' $first "$($first.Count) times"

    Cold; Open-Timed '--no-session', $big; [void](WaitOpened 'real.bin'); [void][L]::ShowWindow($main, 3); Start-Sleep 1; Reset-Log; $random = [Random]::new(2)
    foreach ($i in 1..$Jumps) { Jump $random.NextInt64($size) }; Start-Sleep -Milliseconds 300
    $all = Times 'visible'; $reads = Times 'read'; Row 'Random jump, until painted' $all "$($all.Count) jumps"; Row '  one read' $reads "$($reads.Count) reads"

    # Typing in one tab, while another one searches all of the file.
    Chord 0x11 0x24; Chord 0x11 0x46; if (-not (WaitFor { ($script:box = Box 'Find and Replace') -ne 0 })) { throw 'no search' }; BoxKeys $box 'not in the file at all{ENTER}'; Start-Sleep -Milliseconds 300; BoxKeys $box '{ESC}'
    Chord 0x11 0x4E; Reset-Log; foreach ($i in 1..500) { [void][W]::PostMessage($textView, 0x102, $(if ($i % 60) { 97 + $i % 26 } else { 13 }), 0); Start-Sleep -Milliseconds 15 }
    Start-Sleep -Milliseconds 200; $all = Times 'visible'; Row 'Typing during a search' $all "$($all.Count) keys"
    Chord 0x11 0x09; $busy = "$(Status)" -match 'Working'; "The search was still running: $busy"; Chord @() 0x1B; Start-Sleep -Milliseconds 300

    # A wheel that turns 120 times a second.
    Reset-Log; $sw.Restart(); $sent = 0; while ($sw.Elapsed.TotalSeconds -lt $Seconds) { if ($sw.Elapsed.TotalSeconds * 120 -ge $sent) { [void][W]::PostMessage($hexView, 0x20A, -120 -shl 16, 0); $sent++ } else { [Threading.Thread]::Sleep(1) } }
    Start-Sleep -Milliseconds 300; $all = Times 'paint'; Row 'Scrolling' $all "$sent turns and $($all.Count) paints in $Seconds s, $(@($all | Where-Object { $_ -gt 1000 / 120 }).Count) longer than 1/120 s"
    $p.Refresh(); 'Private memory {0:n0} MB, after going through the file' -f ($p.PrivateMemorySize64 / 1MB); $p.Kill(); $p.WaitForExit()

    # Ten tabs: small files, one of 200 MB and the large one.
    $paths = @(foreach ($i in 1..8) { $one = "$fx\$i.txt"; [IO.File]::WriteAllText($one, "line of text`r`n" * 1500); $one }) + "$TestFixtures\line.txt", $big
    Launch (@('--no-session') + $paths); [void](WaitFor { (TabNames).Count -eq 10 }); Start-Sleep 5; foreach ($i in 1..10) { Chord 0x11 0x09; Start-Sleep -Milliseconds 200 }; $p.Refresh(); 'Private memory {0:n0} MB with {1} tabs' -f ($p.PrivateMemorySize64 / 1MB), (TabNames).Count
} catch { "FAIL $_ at line $($_.InvocationInfo.ScriptLineNumber)" }
finally { $env:OXIED_TIMINGS = $null; if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() }; Remove-Item $fx, $TestData -Recurse -Force -ErrorAction SilentlyContinue }
