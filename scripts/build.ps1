# Builds the program from the code as it is now, into dist\dev\ox.exe.
# Usage: .\scripts\build.ps1 [-Run] [-Test]
#   -Run   starts it afterwards
#   -Test  runs Clippy and the unit tests first
# The copy leaves target free, so the next build works while it runs. The
# package for a release is made by package.ps1.
param([switch]$Run, [switch]$Test)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Push-Location (Split-Path $PSScriptRoot)
try {
    if ($Test) {
        cargo clippy --workspace --all-targets --locked -- -D warnings
        cargo test --workspace --locked
    }
    cargo build --release --locked -p oxied-windows
    $exe = Join-Path $PWD 'dist\dev\ox.exe'
    [void](New-Item (Split-Path $exe) -ItemType Directory -Force)
    try { Copy-Item 'target\release\oxied-windows.exe' $exe }
    catch { throw "Built, but not copied: close the running $exe first." }
    "Built $exe from $(git describe --always --dirty)"
    if ($Run) { Start-Process $exe }
} finally { Pop-Location }
