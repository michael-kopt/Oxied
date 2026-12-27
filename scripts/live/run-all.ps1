# Runs the live suites on this computer. They take the keyboard, the mouse and
# the screen; run-vm.ps1 does it in a virtual machine.
#   pwsh -STA -File scripts\live\run-all.ps1 [-Exe <path>] [-Names open,jump]
param([string]$Exe, [string[]]$Names)
. (Join-Path $PSScriptRoot 'guard.ps1')
. (Join-Path $PSScriptRoot 'suites.ps1')
if (-not $Exe) { $Exe = Join-Path $PSScriptRoot '..\..\dist\dev\ox.exe' }
$Exe = (Resolve-Path $Exe).Path
$Names = if ($Names) { @($Names -split ',') } else { $Suites }
$total = 0
foreach ($name in $Names) {
    Write-Host "== $name"
    & pwsh -STA -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot "verify-$name.ps1") -Exe $Exe -Root $TestWork |
        Where-Object { $_ -match '^(FAIL|\d+ failure)' }
    $total += $LASTEXITCODE
}
Write-Host "total failures: $total"
exit $total
