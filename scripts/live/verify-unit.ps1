# The unit tests, which run-vm.ps1 compiled and packed.
param([string]$Exe, [string]$Root)
. (Join-Path $PSScriptRoot 'guard.ps1')
$fx = "${TestRoot}unit"; Remove-Item $fx -Recurse -Force -ErrorAction SilentlyContinue
Expand-Archive "$fx.zip" $fx
$env:OXIED_TEST_DIR = "$fx\tmp"; $failures = 0
foreach ($test in Get-ChildItem $fx -Filter *.exe) {
    $lines = @(& $test.FullName 2>&1 | ForEach-Object { "$_" }); $code = $LASTEXITCODE
    $lines -match '^test .* ok$' -replace '^test (.*) \.\.\. ok$', 'PASS $1'
    if ($code -or -not ($lines -match '^test result: ok')) { $failures++; "FAIL $($test.Name) exit=$code : $(($lines -match 'panicked|FAILED|assertion|left:|right:') -join ' | ')"; $lines | Write-Host }
}
Remove-Item $fx, "$fx.zip" -Recurse -Force
"$failures failure(s)"
exit $failures
