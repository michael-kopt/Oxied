# Builds the release and packs it as dist\ox-<version>-windows-x64.zip.
# What is in the ZIP also stays in dist\ox-<version>-windows-x64.
# Usage: .\scripts\package.ps1
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$target = 'x86_64-pc-windows-msvc'
$flags = $env:RUSTFLAGS
Push-Location $root
try {
    # Without this ox.exe needs VCRUNTIME140.dll, which a new Windows lacks.
    $env:RUSTFLAGS = '-C target-feature=+crt-static'
    cargo build --release --locked -p oxied-windows --target $target
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed ($LASTEXITCODE)" }
    $packages = (cargo metadata --format-version 1 --locked --filter-platform $target | ConvertFrom-Json).packages
    $version = ($packages | Where-Object name -eq 'oxied-windows').version
    $name = "ox-$version-windows-x64"

    $dist = Join-Path $root 'dist'
    $stage = Join-Path $dist $name
    if (Test-Path $stage) { Remove-Item $stage -Recurse }
    New-Item -ItemType Directory $stage | Out-Null
    $exe = Join-Path $stage 'ox.exe'
    Copy-Item "target\$target\release\oxied-windows.exe" $exe
    $bytes = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($exe))
    if ($bytes -match '(?i)(vcruntime|msvcp)\d+\w*\.dll|api-ms-win-crt-') { throw "ox.exe needs $($Matches[0])" }

    Copy-Item 'docs\README.txt', 'docs\SHORTCUTS.txt', 'docs\RELEASE-NOTES.txt' $stage
    Copy-Item 'crates\oxied-windows\assets\dprint.json' $stage
    Copy-Item 'LICENSE-MIT' "$stage\LICENSE-MIT.txt"
    Copy-Item 'LICENSE-APACHE' "$stage\LICENSE-APACHE.txt"
    # So do the licenses of Rust's own library and of the packages.
    Copy-Item (Join-Path (rustc --print sysroot) 'share\doc\rust\COPYRIGHT-library.html') "$stage\THIRD-PARTY-RUST-LIBRARY.html"
    Copy-Item 'crates\oxied-windows\assets\PHOSPHOR-LICENSE.txt' "$stage\THIRD-PARTY-PHOSPHOR.txt"
    $used = cargo tree --locked -p oxied-windows --edges normal --target $target --prefix none --format '{p}' |
        ForEach-Object { ($_ -split ' ')[0, 1] -join ' ' } | Sort-Object -Unique
    $text = foreach ($package in $packages | Where-Object { $_.source -and "$($_.name) v$($_.version)" -in $used } | Sort-Object name) {
        "===== $($package.name) $($package.version) - $($package.license)"
        $files = Get-ChildItem (Split-Path $package.manifest_path) -File | Where-Object Name -match '^(LICEN[CS]E|COPYING|NOTICE|UNLICENSE)'
        if (-not $files) { throw "No license file in $($package.name); see $($package.repository)" }
        foreach ($file in $files) { "--- $($file.Name)"; Get-Content $file.FullName -Raw }
    }
    $text | Set-Content "$stage\THIRD-PARTY-PACKAGES.txt" -Encoding utf8

    function Sum($file) { "$((Get-FileHash $file.FullName -Algorithm SHA256).Hash.ToLowerInvariant())  $($file.Name)" }
    $sums = Get-ChildItem $stage -File | ForEach-Object { Sum $_ }
    $sums | Set-Content "$stage\SHA256SUMS.txt" -Encoding ascii
    $zip = Join-Path $dist "$name.zip"
    Compress-Archive $stage $zip -Force
    # LF at the end, or sha256sum on other systems looks for a file "...zip\r".
    "$(Sum (Get-Item $zip))`n" | Set-Content "$zip.sha256" -Encoding ascii -NoNewline
    Write-Host "Packed $zip ($([math]::Round((Get-Item $zip).Length / 1MB, 2)) MB)"
}
finally {
    $env:RUSTFLAGS = $flags
    Pop-Location
}
