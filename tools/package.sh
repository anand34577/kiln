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
kit=target/starter
sums="SHA256SUMS-$system-$machine.txt"
case "${1:-}" in
  "") ;;
  --with-esp32)
    kit=target/starter-esp32
    name="$name-esp32"
    sums="SHA256SUMS-$system-$machine-esp32.txt"
    ;;
  *) echo "Usage: $0 [--with-esp32]" >&2; exit 1 ;;
esac
mkdir -p target/dist
work=$(mktemp -d target/dist/stage.XXXXXXXX)
trap 'rm -rf "$work"' EXIT INT TERM
stage="$work/$name"
mkdir -p "$stage"
cp target/release/kiln README.md LICENSE assets/fonts/*-OFL.txt "$stage/"
test -s "$kit/manifest.json" || { echo "Run python3 tools/starter.py with the matching option"; exit 1; }
python3 tools/package_docs.py "$stage"
cp -R "$kit" "$stage/starter"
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
  sha256sum "$name.tar.gz" > "$sums"
else
  shasum -a 256 "$name.tar.gz" > "$sums"
fi
cat "$sums"
