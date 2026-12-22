# Package a release build for Windows: an installer when Inno Setup 6 is there,
# a portable zip, their SHA-256 sums and, with -BaseUrl, the latest.json that
# Kiln's update check reads.
#
#   cargo build --release --locked
#   ./tools/package.ps1 -BaseUrl https://example.com/kiln/v0.1.0
param(
    [string]$BaseUrl = '',
    [string]$Notes = '',
    [switch]$NoInstaller,
    [switch]$WithESP32
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$program = Join-Path $root 'target\release\kiln.exe'
if (-not (Test-Path $program)) { throw 'Build first: cargo build --release --locked' }
$manifest = Get-Content (Join-Path $root 'Cargo.toml') -Raw
if ($manifest -notmatch '(?m)^version = "([^"]+)"') { throw 'No version in Cargo.toml' }
$version = $Matches[1]
$dist = Join-Path $root 'target\dist'
New-Item -ItemType Directory -Force $dist | Out-Null

$kit = Join-Path $root $(if ($WithESP32) { 'target/starter-esp32' } else { 'target/starter' })
if (-not (Test-Path (Join-Path $kit 'manifest.json'))) { throw 'Run python tools/starter.py to prepare offline tools.' }
$made = @()
$name = "kiln-$version-windows-x86_64"
if ($WithESP32) {
    if ($BaseUrl) { throw 'The offline ESP32 archive uses separate distribution.' }
    $name += '-esp32'
    $NoInstaller = $true
}
$zip = Join-Path $dist "$name.zip"
$stage = Join-Path (Join-Path $dist ([guid]::NewGuid().ToString())) $name
New-Item -ItemType Directory -Force $stage | Out-Null
Copy-Item -LiteralPath $kit -Destination (Join-Path $stage 'starter') -Recurse -Force
Copy-Item $program, (Join-Path $root 'README.md'), (Join-Path $root 'LICENSE') $stage -Force
Copy-Item (Join-Path $root 'assets\fonts\*-OFL.txt') $stage -Force
python (Join-Path $root 'tools/package_docs.py') $stage
if ($LASTEXITCODE) { throw 'Public documentation staging failed' }
# Only distribute example source. Local build trees may contain firmware or credentials.
foreach ($relative in @(
    'examples/README.md','examples/Blink/Blink.ino','examples/ESP32Info/ESP32Info.ino',
    'examples/PlatformIOBlink/platformio.ini','examples/PlatformIOBlink/src/main.cpp',
    'examples/PlatformIOBlink/include/blink.h','examples/PlatformIOBlink/test/test_blink/test_main.cpp',
    'examples/plugins/tidy/plugin.toml','examples/plugins/tidy/plugin.wat','examples/plugins/tidy/plugin.wasm'
)) {
    $dest = Join-Path $stage $relative
    New-Item -ItemType Directory -Path (Split-Path -Parent $dest) -Force | Out-Null
    Copy-Item -LiteralPath (Join-Path $root $relative) -Destination $dest
}
if ($WithESP32) {
    # Use libarchive ZIP64 for the multi-gigabyte kit.
    tar.exe -a -cf $zip -C (Split-Path -Parent $stage) $name
    if ($LASTEXITCODE -ne 0) { throw 'ESP32 archive creation failed' }
} else {
    Compress-Archive -Path $stage -DestinationPath $zip -Force
}
$made += $zip
# A leftover staging folder in dist is how an older extraction gets picked by a
# wildcard later, so the copy is removed once the archive exists.
$stagingRoot = (Resolve-Path -LiteralPath (Split-Path -Parent $stage)).Path
if ((Split-Path -Parent $stagingRoot) -ne (Resolve-Path -LiteralPath $dist).Path -or
    (Split-Path -Leaf $stagingRoot) -notmatch '^[a-f0-9]{8}(-[a-f0-9]{4}){3}-[a-f0-9]{12}$') {
    throw "Unexpected staging directory $stagingRoot"
}

if (-not $NoInstaller) {
    $inno = @("${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:ProgramFiles\Inno Setup 6\ISCC.exe") |
        Where-Object { Test-Path $_ } | Select-Object -First 1
    if (-not $inno) { throw 'Inno Setup 6 was not found. Use -NoInstaller for the zip alone.' }
    & $inno /Qp "/DPublicDocs=$stage\docs" "/DAppVersion=$version" (Join-Path $root 'packaging\windows\kiln.iss')
    if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed with $LASTEXITCODE" }
    $made += Join-Path $dist "$name-setup.exe"
}

Remove-Item -LiteralPath $stagingRoot -Recurse -Force
$sums = foreach ($file in $made) {
    '{0}  {1}' -f (Get-FileHash $file -Algorithm SHA256).Hash.ToLower(), (Split-Path -Leaf $file)
}
$checksumFile = if ($WithESP32) { 'SHA256SUMS-windows-esp32.txt' } else { 'SHA256SUMS-windows.txt' }
[IO.File]::WriteAllLines((Join-Path $dist $checksumFile), [string[]]$sums)

if ($BaseUrl) {
    $file = $made[-1]
    $feed = [ordered]@{
        version = $version
        notes = $Notes
        files = [ordered]@{
            'windows-x86_64' = [ordered]@{
                url = '{0}/{1}' -f $BaseUrl.TrimEnd('/'), (Split-Path -Leaf $file)
                sha256 = (Get-FileHash $file -Algorithm SHA256).Hash.ToLower()
                size = (Get-Item $file).Length
            }
        }
    }
    [IO.File]::WriteAllText((Join-Path $dist 'latest.json'), ($feed | ConvertTo-Json -Depth 5))
}
$sums
