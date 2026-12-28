# Runs the live suites in the virtual machine, not on this PC, and shows what failed.
#   pwsh -File scripts\live\run-vm.ps1 [-Exe <path>] [-Names open,jump]
# Besides the suites there are unit (the unit tests), clean (the packed ZIP) and
# measure, measure-save, measure-views, measure-load and measure-against, which compares with the
# older program -Against. Nothing opens a window on this PC: the
# machine is started without one if it is off. The test account has to sign in by
# itself. What is
# special to it is in local\vm.psd1, see vm.ps1. Ferrum Navigator's suites can
# use the same machine, but never at the same time: both need its screen.
param([string]$Exe, [string[]]$Names, [string]$Against)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'suites.ps1')
. (Join-Path $PSScriptRoot 'vm.ps1')
if (-not $Exe) { $Exe = Join-Path $PSScriptRoot '..\..\dist\dev\ox.exe' }
$Exe = (Resolve-Path $Exe).Path
$Names = if ($Names) { @($Names -split ',') } else { $Suites }
Start-TestVm 180
$id = Get-Date -Format 'MMdd-HHmmss'; $there = 'C:\Oxied'; $pwsh = $Vm.Pwsh
$local = "$LocalRoot\out\vm-$id"; [void][IO.Directory]::CreateDirectory("$local\scripts")
# Right after signing in, the part of VMware Tools that reaches the desktop is not there yet.
$wait = [Diagnostics.Stopwatch]::StartNew()
do { $r = Guest 40 listProcessesInGuest; $ready = -not $VmExit -and $r -match 'explorer\.exe' -and $r -match "owner=[^,]*\\$([regex]::Escape($VmUser.UserName)), cmd=vmtoolsd\.exe"; if (-not $ready) { Start-Sleep 5 } } while (-not $ready -and $wait.Elapsed.TotalSeconds -lt 60)
if (-not $ready) { throw "the machine is not ready: $($r -split "`n" | Select-Object -Last 1)" }
if ((Guest 20 fileExistsInGuest $pwsh) -notmatch 'file exists') { throw "no PowerShell 7 in the machine at $pwsh" }
if ($r -match 'fn-\d{4}-\d{6}\.exe') { throw 'a run of Ferrum Navigator is using the machine' }
if ((Guest 20 directoryExistsInGuest $there) -notmatch 'directory exists') { $r = Guest 20 createDirectoryInGuest $there; if ($VmExit) { throw "making $there : $r" } }
Copy-Item "$PSScriptRoot\*.ps1" "$local\scripts" -Exclude vm.ps1, run-*.ps1
Compress-Archive "$local\scripts" "$local\scripts.zip"
$more = @()
if ('unit' -in $Names) {
    # As in the package: the machine has no Visual C++ runtime.
    $flags = $env:RUSTFLAGS; $env:RUSTFLAGS = '-C target-feature=+crt-static'; Push-Location "$PSScriptRoot\..\.."
    try { $built = cargo test --workspace --locked --no-run --target x86_64-pc-windows-msvc --message-format=json; if ($LASTEXITCODE) { throw 'the tests do not compile' } }
    finally { $env:RUSTFLAGS = $flags; Pop-Location }
    $tests = @($built | ConvertFrom-Json | Where-Object { $_.profile.test -and $_.executable } | ForEach-Object executable)
    Compress-Archive $tests "$local\unit.zip"; $more += , @("$local\unit.zip", "$there\unit.zip")
}
if ($Against) { $more += , @((Resolve-Path $Against).Path, "$there\against.exe") }
# The suite format also runs the real dprint, if these are here: its program and
# the plugins that assets\dprint.json names, as they were downloaded.
$dprint = @(Get-ChildItem "$LocalRoot\dprint" -File -Include dprint.exe, *.wasm -Recurse -ErrorAction Ignore)
if ('format' -in $Names -and $dprint) {
    Compress-Archive (@($dprint.FullName) + (Resolve-Path "$PSScriptRoot\..\..\crates\oxied-windows\assets\dprint.json").Path) "$local\dprint.zip"
    $more += , @("$local\dprint.zip", "$there\dprint.zip")
}
if ('clean' -in $Names) { $more += , @((Get-ChildItem "$PSScriptRoot\..\..\dist\ox-*.zip" | Sort-Object LastWriteTime | Select-Object -Last 1).FullName, "$there\package.zip") }
$go = @"
`$there='$there'; `$out="`$there\out\$id"; [void][IO.Directory]::CreateDirectory(`$out)
`$env:OXIED_TEST_ROOT=`$there; `$env:OXIED_TEST_OUT=`$out
Add-Type 'using System.Runtime.InteropServices;public static class A{[DllImport("kernel32.dll")]public static extern uint SetThreadExecutionState(uint f);}'
[void][A]::SetThreadExecutionState([uint32]2147483651)   # the screen stays on while this runs
Expand-Archive "`$there\scripts-$id.zip" `$there -Force
foreach(`$n in '$($Names -join "','")'){
  # One that is left from before would take the files of the next start.
  Get-Process 'ox-*' -ErrorAction Ignore | Stop-Process -Force
  `$sw=[Diagnostics.Stopwatch]::StartNew()
  `$q=Start-Process '$pwsh' "-STA -NoProfile -ExecutionPolicy Bypass -File `$(if(Test-Path `$there\scripts\verify-`$n.ps1){"`$there\scripts\verify-`$n.ps1"}else{"`$there\scripts\`$n.ps1"}) -Exe `$there\ox-$id.exe -Root `$there\work" -PassThru -NoNewWindow -RedirectStandardOutput "`$out\`$n.log" -RedirectStandardError "`$out\`$n.err"
  `$null=`$q.Handle; `$over=-not `$q.WaitForExit(240000); if(`$over){ `$q.Kill(`$true); Get-Process "ox-$id" -ErrorAction Ignore | Stop-Process -Force }
  `$l=@(Get-Content "`$out\`$n.log"); "`$n `$(if(`$over){'TIMEOUT'}else{"exit=`$(`$q.ExitCode)"}) pass=`$(@(`$l -cmatch '^PASS').Count) sec=`$([int]`$sw.Elapsed.TotalSeconds)" | Add-Content "`$out\summary.txt"
  @(`$l | Where-Object { `$_ -cmatch '^FAIL' -or `$n -match '^measure' }) + @(Get-Content "`$out\`$n.err" | Select-Object -First 5) | Add-Content "`$out\summary.txt" }
Compress-Archive "`$out\*" "`$there\part-$id.zip"
Rename-Item "`$there\part-$id.zip" "result-$id.zip"   # it has this name only when it is complete
"@
[IO.File]::WriteAllText("$local\go.ps1", $go)
foreach ($c in @("$local\scripts.zip", "$there\scripts-$id.zip"), @("$local\go.ps1", "$there\go-$id.ps1"), @($Exe, "$there\ox-$id.exe") + $more) { $r = Guest 60 copyFileFromHostToGuest $c[0] $c[1]; if ($VmExit) { throw "copying $($c[0]): $r" } }
$r = Guest 30 runProgramInGuest -noWait -activeWindow -interactive $pwsh -NoProfile -ExecutionPolicy Bypass -File "$there\go-$id.ps1"; if ($VmExit) { throw "starting: $r" }
$sw = [Diagnostics.Stopwatch]::StartNew(); $result = "$local\result.zip"
do { Start-Sleep 3; [void](Guest 30 copyFileFromGuestToHost "$there\result-$id.zip" $result) } while ($VmExit -and $sw.Elapsed.TotalMinutes -lt 30)
if ($VmExit) { throw "no result after 30 minutes; see $there\out\$id in the machine" }
Expand-Archive $result $local
foreach ($f in "scripts-$id.zip", "go-$id.ps1", "ox-$id.exe", "result-$id.zip") { [void](Guest 20 deleteFileInGuest "$there\$f") }
"after $([int]$sw.Elapsed.TotalSeconds) s, logs in $local"; Get-Content "$local\summary.txt"
exit @(Get-Content "$local\summary.txt" | Where-Object { $_ -match '^(FAIL|\S+ TIMEOUT|\S+ exit=(?!0 ))' }).Count
