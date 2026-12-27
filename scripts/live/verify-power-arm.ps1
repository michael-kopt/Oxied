# M3: brings many programs to the points where a loss of power could do harm.
# They wait there. Not a suite of its own: run-power.ps1 runs it, cuts the power
# of the virtual machine, and runs verify-power-check.ps1 after the next start.
param([Parameter(Mandatory)][string]$Exe, [string]$Root)
. (Join-Path $PSScriptRoot 'guard.ps1')
if (-not $Root) { $Root = $TestWork }
Assert-TestPath $Root
. (Join-Path $PSScriptRoot 'common.ps1')
$fx = Join-Path $Root 'power'
Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue; [void][IO.Directory]::CreateDirectory($fx)
# Nothing of this script may be lost with the power.
function Write-Safe([string]$path, [scriptblock]$fill) { $f = [IO.File]::Create($path); & $fill $f; $f.Flush($true); $f.Close() }
# Through the shell, so that the programs do not hold the log of this script.
function Start-Parked([string]$path, [string]$stage) {
    $old = $env:LOCALAPPDATA, $env:APPDATA; $env:LOCALAPPDATA = $env:APPDATA = "$case\data"
    $env:OXIED_STAGE = if ($stage) { "$stage=$case\parked" } else { $null }
    try { $script:p = if ($path) { Start-Process $Exe "`"$path`"" -PassThru } else { Start-Process $Exe -PassThru } }
    finally { $env:LOCALAPPDATA, $env:APPDATA = $old; $env:OXIED_STAGE = $null }
    if (-not (WaitFor { $script:p.Refresh(); $script:p.HasExited -or $script:p.MainWindowHandle -ne 0 } 10000) -or $p.HasExited) { throw 'no window' }
    Use-Window
}
try {
    foreach ($stage in 'journal-half', 'checkpoint-written', 'save-writing', 'save-written', 'save-noted', 'save-replaced', 'patch-recorded', 'patch-writing', 'patch-written') {
        $case = "$fx\$stage"; [void][IO.Directory]::CreateDirectory("$case\data")
        if ($stage -match 'patch') {
            Write-Safe "$case\big.bin" { param($f) $f.SetLength(70MB); foreach ($at in 1000, 60000000) { $f.Position = $at; $f.Write([Text.Encoding]::ASCII.GetBytes('old bytes')) } }
            Start-Parked "$case\big.bin" $stage; [void](WaitOpened 'big.bin'); foreach ($at in 1000, 60000000) { GoTo "$at"; Keys '4E4557' }
            [void](WaitFor { (BytesAt 60000000 3) -eq 'NEW' }); Choose 164; Answer 'y'
        } else {
            Write-Safe "$case\text.txt" { param($f) $f.Write([Text.Encoding]::ASCII.GetBytes('base')) }
            Start-Parked "$case\text.txt" $stage; [void](WaitOpened 'text.txt')
            if ($stage -match 'save') { Keys 'new'; Chord 0x11 0x53 } elseif ($stage -match 'journal') { Keys '1'; Start-Sleep 2; Keys '2' } else { Keys '1' }
        }
        Check "waits at $stage" (WaitFor { Test-Path "$case\parked" } 8000) "'$((Status) -join '|')'"
    }
    # And one in which somebody is typing when it happens.
    $case = "$fx\typing"; [void][IO.Directory]::CreateDirectory("$case\data"); Start-Parked; Chord 0x11 0x4E
    [void](Start-Process ([Environment]::ProcessPath) "-NoProfile -ExecutionPolicy Bypass -File `"$PSScriptRoot\power-type.ps1`" -View $textView -Log `"$case\sent.txt`"" -WindowStyle Hidden -PassThru)
    Check 'typing has begun' (WaitFor { (Title) -eq '*new 1 - Oxied' } 15000) "'$(Title)'"
} catch { Check 'the script ran to its end' $false "$_ at line $($_.InvocationInfo.ScriptLineNumber)" }
Write-Host "$failures failure(s)"
exit $failures
