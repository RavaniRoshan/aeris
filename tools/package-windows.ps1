# Build the Aeris Windows x86_64 portable package (unsigned preview artifacts).
# Run with PowerShell 7 on native Windows x64 (MSVC toolchain, pinned by rust-toolchain.toml).
# Produces dist\aeris-<version>-windows-x86_64.zip + SHA256SUMS entry.
# The ZIP is a per-user portable install: extract anywhere, run bin\aeris-desktop.exe.
# An Inno Setup .exe installer can be layered on the same staging tree later; see
# packaging/windows/README-windowspackaging in docs/v2/evidence (unsigned preview only).
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$root = Split-Path $PSScriptRoot
Set-Location $root
if (!(rustc -vV | Select-String '^host: x86_64-pc-windows-msvc$')) {
    throw 'Requires native x86_64-pc-windows-msvc'
}
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"' | Select-Object -First 1).Matches.Groups[1].Value
$name = "aeris-$version-windows-x86_64"
$stage = Join-Path $env:TEMP ("aeris-pkg-" + [guid]::NewGuid())
$out = Join-Path $stage $name
New-Item -ItemType Directory -Force -Path (Join-Path $out "bin") | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $out "share\doc\aeris") | Out-Null
try {
    cargo build --locked --release -q -p aeris-desktop -p aeris-headless -p aeris-js-shell
    foreach ($b in @("aeris-desktop", "aeris-headless", "aeris-js")) {
        Copy-Item "target\release\$b.exe" (Join-Path $out "bin\$b.exe")
    }
    # SBOM (best effort; generation is offline python).
    & python3 tools\sbom.py (Join-Path $out "share\doc\aeris\sbom.cdx.json") 2>$null
    New-Item -ItemType Directory -Force -Path "dist" | Out-Null
    $zip = Join-Path "dist" "$name.zip"
    if (Test-Path $zip) { Remove-Item $zip }
    Compress-Archive -Path $out -DestinationPath $zip
    $hash = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
    "$hash  $(Split-Path $zip -Leaf)" | Out-File -Encoding ascii "dist\SHA256SUMS.windows" -Append
    Write-Host "dist\$name.zip"
    Write-Host "SHA256: $hash"
} finally {
    Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue
}
