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
    # Keep the browser gate red until the platform adapters and confinement work.
    cargo build --locked --release -p aeris-desktop -p aeris-headless
    $env:AERIS_PROFILE = Join-Path $tmp 'profile'
    & "$target/release/aeris-headless.exe" render tests/fixtures/m2-render.html "$tmp/render.png"
    if (!(Test-Path "$tmp/render.png" -PathType Leaf)) { throw 'Missing render output' }
    & "$target/release/aeris-desktop.exe" --smoke tests/fixtures/m2-render.html
} finally {
    Remove-Item -LiteralPath $tmp -Recurse -Force
}
