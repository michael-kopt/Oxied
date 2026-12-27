# Types into a view until the power goes. The log has the time of every letter in
# ms, a line each, and is on the disk before the letter is sent.
param([Parameter(Mandatory)][long]$View, [Parameter(Mandatory)][string]$Log)
Add-Type 'using System; using System.Runtime.InteropServices; public static class T { [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l); }'
$file = [IO.FileStream]::new($Log, 'Create', 'Write', 'Read', 1, [IO.FileOptions]::WriteThrough)
$sw = [Diagnostics.Stopwatch]::StartNew()
for ($i = 0; $sw.Elapsed.TotalMinutes -lt 4; $i++) {
    $file.Write([Text.Encoding]::ASCII.GetBytes("$($sw.ElapsedMilliseconds)`n")); $file.Flush($true)
    if (-not [T]::PostMessageW($View, 0x102, 97 + $i % 26, 0)) { break }
    Start-Sleep -Milliseconds 30
}
