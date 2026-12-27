# M0 exit check: the staged executable opens a window and exits cleanly when closed.
# Usage: .\scripts\smoke-test.ps1 [-Exe <path to ox.exe>]
param([string]$Exe = (Get-ChildItem (Join-Path (Split-Path -Parent $PSScriptRoot) "dist\ox-*-windows-x64\ox.exe") | Sort-Object LastWriteTime | Select-Object -Last 1))
$ErrorActionPreference = 'Stop'

if (-not $Exe -or -not (Test-Path $Exe)) { throw "Not found: $Exe (run scripts\package.ps1 first)" }

$process = Start-Process -FilePath $Exe -ArgumentList '--no-session' -PassThru
try {
    $deadline = (Get-Date).AddSeconds(10)
    while ($process.MainWindowHandle -eq 0) {
        if ($process.HasExited) { throw "ox.exe exited early with code $($process.ExitCode)" }
        if ((Get-Date) -gt $deadline) { throw 'Main window did not appear within 10 s' }
        Start-Sleep -Milliseconds 100
        $process.Refresh()
    }
    Write-Host "Window '$($process.MainWindowTitle)' opened after $([int]((Get-Date) - $process.StartTime).TotalMilliseconds) ms"

    if (-not $process.CloseMainWindow()) { throw 'WM_CLOSE could not be delivered' }
    if (-not $process.WaitForExit(5000)) { throw 'ox.exe did not exit within 5 s of WM_CLOSE' }
    if ($process.ExitCode -ne 0) { throw "ox.exe exited with code $($process.ExitCode)" }
    Write-Host 'Smoke test passed: clean exit (code 0)'
}
finally {
    if (-not $process.HasExited) { $process.Kill() }
}
