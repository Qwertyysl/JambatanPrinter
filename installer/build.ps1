# Builds dist\Jambatan-Setup.exe. Needs Rust and NSIS.
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot)
# Without this the program would need Microsoft's C++ runtime installed.
$env:RUSTFLAGS = '-C target-feature=+crt-static'
cargo build --release --target x86_64-pc-windows-msvc -p jambatan
if ($LASTEXITCODE) { exit $LASTEXITCODE }
$version = (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).packages.Where({ $_.name -eq 'jambatan' }).version
New-Item -ItemType Directory -Force dist | Out-Null
$exe = Resolve-Path 'target\x86_64-pc-windows-msvc\release\jambatan.exe'
$nsis = (Get-Command makensis -ErrorAction SilentlyContinue).Source ?? "${env:ProgramFiles(x86)}\NSIS\makensis.exe"
& $nsis /V2 "/DVERSION=$version" "/DEXE=$exe" "/DOUT=$PWD\dist\Jambatan-Setup.exe" installer\jambatan.nsi
if ($LASTEXITCODE) { exit $LASTEXITCODE }
Get-Item $exe, dist\Jambatan-Setup.exe | Format-Table Name, Length
