# Cuts the power of the virtual machine while many programs are at the points
# where that could do harm, and looks at what is there after the next start.
#   pwsh -File scripts\live\run-power.ps1 [-Exe <path>]
# The machine must be on. It is switched off hard, so nothing else may run in it.
param([string]$Exe)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'vm.ps1')
if (-not $Exe) { $Exe = Join-Path $PSScriptRoot '..\..\dist\dev\ox.exe' }
$run = { param($name) & ([Environment]::ProcessPath) -NoProfile -File (Join-Path $PSScriptRoot 'run-vm.ps1') -Exe $Exe -Names $name | Out-Host; if ($LASTEXITCODE) { exit $LASTEXITCODE } }
& $run 'power-arm'
$r = Vm 60 stop hard; if ($VmExit) { throw "switching off: $r" }
'the power is off'
Start-TestVm 180
& $run 'power-check'
