# Makes the large files that the live suites open, in local\fixtures. Leaves
# alone what is there already.
#   pwsh -File scripts\live\make-fixtures.ps1
# huge.bin   2 TiB, sparse: takes almost no space. For addresses only; reads of
#            its empty parts need no disk, so never use it for timings.
# markers.csv says which 16 bytes are at which offset of it.
# line.txt   200 MiB without a line break, more than the page cache holds.
#            Every 16 bytes are their offset in 15 digits, and a space.
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'guard.ps1')
Add-Type @'
using System; using System.IO; using System.Runtime.InteropServices; using Microsoft.Win32.SafeHandles;
public static class Sparse {
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool DeviceIoControl(SafeFileHandle h, uint code, IntPtr i, int ni, IntPtr o, int no, out int n, IntPtr overlapped);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern uint GetCompressedFileSizeW(string path, out uint high);
    public static void Set(FileStream f) { int n; if (!DeviceIoControl(f.SafeFileHandle, 0x900C4, IntPtr.Zero, 0, IntPtr.Zero, 0, out n, IntPtr.Zero)) throw new IOException("this drive has no sparse files", Marshal.GetHRForLastWin32Error()); }
    public static long OnDisk(string path) { uint high; uint low = GetCompressedFileSizeW(path, out high); return ((long)high << 32) | low; }
}
'@
$huge = "$TestFixtures\huge.bin"; $list = "$TestFixtures\markers.csv"
[void][IO.Directory]::CreateDirectory($TestFixtures)
Add-Type @'
using System.IO; using System.Text;
public static class Line {
    public static void Make(string path, long length) {
        using (var f = new FileStream(path + ".part", FileMode.Create)) {
            var block = new byte[1 << 20];
            for (long at = 0; at < length; at += block.Length) {
                for (int i = 0; i < block.Length; i += 16) {
                    long value = at + i;
                    for (int d = 14; d >= 0; d--) { block[i + d] = (byte)"0123456789ABCDEF"[(int)(value & 15)]; value >>= 4; }
                    block[i + 15] = 32;
                }
                f.Write(block, 0, block.Length);
            }
        }
        File.Move(path + ".part", path, true);
    }
}
'@
$line = "$TestFixtures\line.txt"
if (Test-Path $line) { 'line.txt is there' } else { [Line]::Make($line, 200MB); 'line.txt made' }
if ((Test-Path $huge) -and (Test-Path $list)) { return 'huge.bin is there' }
[long]$length = 2TB
# Around the limits of 32 bits and of a page, and at both ends.
[long[]]$places = 0, 65528, (2GB - 8), (4GB - 16), 4GB, (1TB - 8), (1TB + 48), ($length - 16)
$file = [IO.FileStream]::new($huge, 'Create', 'ReadWrite', 'None')
try {
    [Sparse]::Set($file)     # before it grows, or Windows would reserve it all
    $file.SetLength($length)
    $lines = foreach ($at in $places) {
        $marker = '@{0:X13}@#' -f $at
        $file.Position = $at; $file.Write([Text.Encoding]::ASCII.GetBytes($marker), 0, 16)
        "$at,$marker"
    }
} catch { $file.Close(); Remove-Item $huge -Force; throw }
$file.Close()
@('offset,text') + $lines | Set-Content $list -Encoding ascii
"huge.bin made: $length bytes, $([math]::Round([Sparse]::OnDisk($huge) / 1KB)) KB on disk"
