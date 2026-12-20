#!/bin/sh
# Package a release build for Linux or macOS as an archive with its SHA-256 sum.
#   cargo build --release --locked && ./tools/package.sh
set -eu
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
case "$(uname -s)" in
  Linux) system=linux ;;
  Darwin) system=macos ;;
  *) echo "Use tools/package.ps1 on Windows" >&2; exit 1 ;;
esac
machine=$(uname -m)
[ "$machine" = arm64 ] && machine=aarch64
name="kiln-$version-$system-$machine"
mkdir -p target/dist
work=$(mktemp -d target/dist/stage.XXXXXXXX)
trap 'rm -rf "$work"' EXIT INT TERM
stage="$work/$name"
mkdir -p "$stage"
cp target/release/kiln README.md LICENSE assets/fonts/*-OFL.txt "$stage/"
test -s target/starter/manifest.json || { echo "Run python3 tools/starter.py"; exit 1; }
cp -R docs target/starter "$stage/"
for file in examples/README.md examples/Blink/Blink.ino examples/ESP32Info/ESP32Info.ino examples/PlatformIOBlink/platformio.ini examples/PlatformIOBlink/src/main.cpp examples/PlatformIOBlink/include/blink.h examples/PlatformIOBlink/test/test_blink/test_main.cpp examples/plugins/tidy/plugin.toml examples/plugins/tidy/plugin.wat examples/plugins/tidy/plugin.wasm; do
  mkdir -p "$stage/$(dirname "$file")"
  cp "$file" "$stage/$file"
done
if [ "$system" = linux ]; then
  cp packaging/linux/kiln.desktop "$stage/"
  cp assets/icon/kiln-256.png "$stage/kiln.png"
fi
tar -czf "target/dist/$name.tar.gz" -C "$work" "$name"
cd target/dist
if command -v sha256sum >/dev/null; then
  sha256sum "$name.tar.gz" > "SHA256SUMS-$system-$machine.txt"
else
  shasum -a 256 "$name.tar.gz" > "SHA256SUMS-$system-$machine.txt"
fi
cat "SHA256SUMS-$system-$machine.txt"
