# The packaged ox.exe as on a new PC, as far as this one allows: unpacked from
# the ZIP, with a new profile and no tools on the path.
param([string]$Exe, [string]$Root)
. (Join-Path $PSScriptRoot 'guard.ps1')
if (-not $Root) { $Root = $TestWork }
Assert-TestPath $Root
$Zip = "${TestRoot}package.zip"   # run-vm.ps1 puts it there
. (Join-Path $PSScriptRoot 'common.ps1')
$fx = Join-Path $Root 'clean-fixture'; Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue
Expand-Archive $Zip "$fx\app"
$exe = (Get-ChildItem "$fx\app" -Recurse -Filter ox.exe).FullName
$readme = Join-Path (Split-Path $exe) 'README.txt'
foreach ($d in 'profile', 'roaming', 'local', 'temp') { [void][IO.Directory]::CreateDirectory("$fx\$d") }
try {
    $id = [Security.Principal.WindowsIdentity]::GetCurrent()
    Check 'runs without administrator rights' (-not ([Security.Principal.WindowsPrincipal]$id).IsInRole('Administrator')) 'elevated'
    $sums = @(Get-Content (Join-Path (Split-Path $exe) 'SHA256SUMS.txt') | Where-Object { $h, $n = $_ -split '\s+', 2; (Get-FileHash (Join-Path (Split-Path $exe) $n)).Hash -ne $h })
    Check 'the checksums in the ZIP fit' ($sums.Count -eq 0) ($sums -join ', ')
    $info = [Diagnostics.ProcessStartInfo]::new($exe); $info.ArgumentList.Add($readme); $info.UseShellExecute = $false; $info.WorkingDirectory = Split-Path $exe
    $keep = 'SystemRoot', 'SystemDrive', 'ComSpec', 'windir', 'USERNAME', 'COMPUTERNAME', 'PROCESSOR_ARCHITECTURE', 'NUMBER_OF_PROCESSORS', 'ProgramData', 'ProgramFiles', 'PUBLIC', 'OS'
    foreach ($n in @($info.Environment.Keys)) { if ($n -notin $keep) { [void]$info.Environment.Remove($n) } }
    $info.Environment['PATH'] = "$env:SystemRoot\System32;$env:SystemRoot"
    $info.Environment['USERPROFILE'] = "$fx\profile"; $info.Environment['APPDATA'] = "$fx\roaming"; $info.Environment['LOCALAPPDATA'] = "$fx\local"; $info.Environment['TEMP'] = $info.Environment['TMP'] = "$fx\temp"
    $script:p = [Diagnostics.Process]::Start($info)
    [void](WaitFor { $script:p.Refresh(); $script:p.HasExited -or $script:p.MainWindowHandle -ne 0 } 10000); Use-Window
    Check 'the window opens and shows the file' (WaitFor { (Title) -eq 'README.txt - Oxied' } 10000) "title='$(Title)'"
    Start-Sleep -Milliseconds 500; $p.Refresh()
    $modules = @($p.Modules | ForEach-Object FileName)
    $other = @($modules | Where-Object { $_ -ne $exe -and $_ -notlike "$env:SystemRoot\*" })
    # Some display drivers and tools of a PC put their own into every program.
    Write-Host "INFO $($modules.Count - 1) DLLs, not from Windows: $($other -join ', ')"
    $runtime = @($modules | Where-Object { $_ -match '\\(vcruntime|msvcp|concrt)\d' -and $_ -like "$fx\*" })
    Check 'it brings and needs no Visual C++ runtime' ($runtime.Count -eq 0) ($runtime -join ', ')
    $code = Quit; Check 'it closes cleanly' ($code -eq 0) "exit=$code"
} catch { Check 'the script ran to its end' $false "$_ at line $($_.InvocationInfo.ScriptLineNumber)" }
finally { if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() } }
Remove-Item $fx -Recurse -Force
Write-Host "$failures failure(s)"
exit $failures
