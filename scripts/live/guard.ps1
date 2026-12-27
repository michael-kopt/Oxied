# Test safety: every file the checks create, change or delete lives in one
# folder, local\ of the project unless OXIED_TEST_ROOT names another.
# Dot-source this first; it stops a script before it can delete anything
# elsewhere.
$TestRoot = if ($env:OXIED_TEST_ROOT) { $env:OXIED_TEST_ROOT } else { Join-Path $PSScriptRoot '..\..\local' }
$TestRoot = [IO.Path]::GetFullPath($TestRoot).TrimEnd('\') + '\'
$TestWork = "${TestRoot}work"
$TestFixtures = "${TestRoot}fixtures"
# Logs and pictures of this run; run-vm.ps1 gives every run its own folder.
$TestOut = if ($env:OXIED_TEST_OUT) { $env:OXIED_TEST_OUT } else { "${TestRoot}out" }

function Assert-TestPath([string]$Path) {
    if (-not $Path) { throw 'Refusing an empty test path' }
    $full = [IO.Path]::GetFullPath($Path.TrimEnd('*'))
    if (-not ($full.TrimEnd('\') + '\').StartsWith($TestRoot, [StringComparison]::OrdinalIgnoreCase)) {
        throw "Refusing to touch '$full': outside $TestRoot"
    }
}

# Shadows the cmdlet for the rest of the script: deletes only test paths.
function Remove-Item {
    [CmdletBinding()]
    param(
        [Parameter(Position = 0, Mandatory)][string[]]$Path,
        [switch]$Recurse,
        [switch]$Force
    )
    foreach ($p in $Path) { Assert-TestPath $p }
    Microsoft.PowerShell.Management\Remove-Item @PSBoundParameters
}
