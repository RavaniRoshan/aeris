# Run with PowerShell on native x64 Windows from a checkout with the pinned MSVC toolchain.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-Location (Split-Path $PSScriptRoot)
if (!(rustc -vV | Select-String '^host: x86_64-pc-windows-msvc$')) {
    throw 'Requires native x86_64-pc-windows-msvc'
}
cargo test --locked -p aeris-js -p aeris-html --lib
cargo build --locked -p aeris-sandbox --lib
cargo build --locked -p aeris-js-shell
$target = (cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json).target_directory
$bin = Join-Path $target 'debug'
$tmp = Join-Path ([IO.Path]::GetTempPath()) ("Aeris Δ " + [guid]::NewGuid())
New-Item -ItemType Directory $tmp | Out-Null
try {
    rustc --edition 2021 packaging/windows/check-sandbox.rs --crate-name check_sandbox --extern "aeris_sandbox=$bin/libaeris_sandbox.rlib" -L "dependency=$bin/deps" -o "$tmp/check.exe"
    & "$tmp/check.exe"
    Set-Content -Encoding utf8NoBOM "$tmp/local.js" 'console.log(6 * 7)'
    if ((& "$bin/aeris-js.exe" "$tmp/local.js") -ne '42') { throw 'JS shell smoke failed' }
    # Browser binaries must build; rendering must fail closed (no Windows
    # sandbox/confinement yet). A successful render here would be a security bug.
    cargo build --locked --release -p aeris-desktop -p aeris-headless
    $env:AERIS_PROFILE = Join-Path $tmp 'profile'
    $renderOk = $false
    try {
        & "$target/release/aeris-headless.exe" render tests/fixtures/m2-render.html "$tmp/render.png" 2>&1 | Out-Null
        $renderOk = $LASTEXITCODE -eq 0
    } catch {
        $renderOk = $false
    }
    if ($renderOk) { throw 'Headless rendered without a sandbox (must fail closed)' }
    Write-Host 'Windows gate: PASS (core tests + fail-closed sandbox verified; desktop adapter pending)'
} finally {
    Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
}
# The expected-failure render above sets $LASTEXITCODE != 0; with
# $PSNativeCommandUseErrorActionPreference the step would still exit 1.
# Explicit success exit:
exit 0
