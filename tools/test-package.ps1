# Validate a locally built Windows distribution. Installer testing is opt-in
# and refuses to run when an existing Kiln installation is registered.
param([switch]$TestInstaller)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$dist = Join-Path $root 'target/dist'
$manifest = Get-Content (Join-Path $root 'Cargo.toml') -Raw
if ($manifest -notmatch '(?m)^version = "([^"]+)"') { throw 'Missing version' }
$version = $Matches[1]
$name = "kiln-$version-windows-x86_64"
$work = Join-Path $root ("target/package-test-" + [guid]::NewGuid())
New-Item -ItemType Directory -Path $work | Out-Null
$exe = Join-Path $root 'target/release/kiln.exe'
$expected = (Get-FileHash -LiteralPath $exe).Hash
function Test-KilnPayload([string] $Directory) {
    $program = Join-Path $Directory 'kiln.exe'
    if ((Get-FileHash -LiteralPath $program).Hash -ne $expected) { throw 'Executable mismatch' }
    $actual = & $program --version
    if ($LASTEXITCODE -ne 0 -or $actual -ne "kiln $version") { throw "Unexpected version $actual" }
    foreach ($file in @('starter/arduino-cli.exe','starter/manifest.json','starter/user/libraries/Servo/library.properties','docs/quick-start.md','examples/Blink/Blink.ino','examples/ESP32Info/ESP32Info.ino','examples/PlatformIOBlink/test/test_blink/test_main.cpp')) {
        if (-not (Test-Path -LiteralPath (Join-Path $Directory $file))) { throw "Missing $file" }
    }
    if (Get-ChildItem -LiteralPath $Directory -Force -Recurse | Where-Object { $_.Name -in '.kiln','.pio','.git','.ferrite','kiln_secrets.h','AGENT-HANDOFF.md','IMPLEMENTATION-LOG.md','HANDOFF.md' }) { throw 'Unexpected local state in bundle' }
    Write-Output "$actual payload verified in $Directory"
}
foreach ($line in Get-Content (Join-Path $dist 'SHA256SUMS-windows.txt')) {
    $hash,$file = $line -split '  ',2
    if ($file -notin "$name.zip","$name-setup.exe") { throw "Unexpected package $file" }
    if ((Get-FileHash -LiteralPath (Join-Path $dist $file)).Hash -ne $hash) { throw "Checksum mismatch for $file" }
}
Expand-Archive -LiteralPath (Join-Path $dist "$name.zip") -DestinationPath $work
Test-KilnPayload (Join-Path $work $name)
if (-not $TestInstaller) { return }
foreach ($hive in 'HKCU:','HKLM:') {
    if (Test-Path -LiteralPath "$hive\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{7D0E8A62-3C0B-4E57-9B1B-6A6C2F1D7A55}_is1") { throw 'Existing installation detected' }
}
# The install folder has a space on purpose: the installer must quote it
# everywhere. It sits under the short temporary folder rather than beside the
# extracted archive, because the starter kit already reaches the Windows path
# limit and a longer root fails the install with a rename error.
$dest = Join-Path ([IO.Path]::GetTempPath()) ("kiln install " + [guid]::NewGuid().ToString('N').Substring(0, 8))
# An argument array, not one string: PowerShell splits a string on spaces and
# would cut the quoted install path in half on the way to the installer.
$flags = @(
    '/CURRENTUSER', '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART',
    '/NOCLOSEAPPLICATIONS', '/NOICONS', '/MERGETASKS="!desktopicon,!path"',
    "/DIR=`"$dest`"", "/GROUP=`"Kiln smoke $([guid]::NewGuid())`""
)
$installer = Start-Process -FilePath (Join-Path $dist "$name-setup.exe") -WindowStyle Hidden -ArgumentList $flags -PassThru -Wait
if ($installer.ExitCode -ne 0) { throw "Installer failed $($installer.ExitCode)" }
try {
    Test-KilnPayload $dest
} finally {
    $uninstaller = Join-Path $dest 'unins000.exe'
    if ((Resolve-Path -LiteralPath $uninstaller).Path -ne $uninstaller) { throw 'Unexpected uninstall location' }
    $cleanup = Start-Process -FilePath $uninstaller -WindowStyle Hidden -ArgumentList '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -PassThru -Wait
    if ($cleanup.ExitCode -ne 0 -or (Test-Path -LiteralPath (Join-Path $dest 'kiln.exe'))) { throw 'Uninstall failed' }
    Write-Output 'Temporary install uninstalled successfully'
}
