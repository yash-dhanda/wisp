# Builds wisp on Windows itself and packs it as target\wisp-windows-x64.zip. This is how releases are made.
#
#   powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1
#
# Needs rustup with the MSVC toolchain. The exe stands alone: .cargo\config.toml links the C runtime into it, and MSVC
# links WebView2's loader. It is checked for that, and for this PC's user name, before it is packed.
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value

# Rust writes the paths of its sources into the exe: they must not tell whose PC this is.
$cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$flags = "target.x86_64-pc-windows-msvc.rustflags=['--remap-path-prefix=$cargo=cargo', '--remap-path-prefix=$((Get-Location).Path)=wisp']"
cargo build --release --locked --target x86_64-pc-windows-msvc --config $flags
if ($LASTEXITCODE -ne 0) { throw 'the build failed' }

$exe = 'target\x86_64-pc-windows-msvc\release\wisp.exe'
$text = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes((Resolve-Path $exe)))
foreach ($bad in 'VCRUNTIME140', 'WebView2Loader.dll', "\Users\$env:USERNAME") {
    if ($text.IndexOf($bad, [StringComparison]::OrdinalIgnoreCase) -ge 0) { throw "the exe mentions $bad" }
}
if ((Get-Item $exe).VersionInfo.ProductVersion -notlike "$version*") { throw "the exe's file properties do not say $version; see scripts/build-windows.sh for assets/wisp.res" }

$out = 'target\wisp-windows-x64'
if (Test-Path $out) { Remove-Item -Recurse $out }
New-Item -ItemType Directory $out | Out-Null
Copy-Item $exe $out
# Windows' own tar, not Compress-Archive: that one writes "\" between folder and file, which is no valid zip.
if (Test-Path "$out.zip") { Remove-Item "$out.zip" }
& "$env:SystemRoot\System32\tar.exe" -a -c -f "$out.zip" -C target wisp-windows-x64
if ($LASTEXITCODE -ne 0) { throw 'the zip could not be made' }
"built $out.zip (wisp $version)"
Get-FileHash "$out\wisp.exe", "$out.zip" -Algorithm SHA256 | ForEach-Object { "$($_.Hash.ToLower())  $(Split-Path $_.Path -Leaf)" }
