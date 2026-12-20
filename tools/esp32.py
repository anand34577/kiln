"""Refresh Kiln's Espressif catalog from a tagged Arduino-ESP32 boards.txt."""
import argparse
import re
from pathlib import Path
from urllib.request import urlopen

VERSION = "4.0.0"
OUTPUT = Path(__file__).resolve().parents[1] / "crates/kiln-build/src/esp32.tsv"


def generate(source, version):
    fields = {}
    for line in source.splitlines():
        key, sep, value = line.strip().partition("=")
        if sep and not key.startswith("#"):
            fields[key.strip()] = value.strip()
    rows = []
    for key, name in fields.items():
        if not re.fullmatch(r"[^.]+\.name", key):
            continue
        board = key.split(".")[0]
        if fields.get(board + ".hide", "false").lower() == "true":
            continue
        chip = fields[board + ".build.mcu"]
        if not re.fullmatch(r"esp32[a-z0-9]*", chip) or not name or ":" in board:
            raise ValueError(f"Review new board definition {board}")
        rows.append(f"esp32:esp32:{board}\t{' '.join(name.split())}\t{chip}")
    if len(rows) < 400:
        raise ValueError("Incomplete ESP32 board list")
    return f"# Espressif Arduino-ESP32 {version} / boards.txt\n" + "\n".join(rows) + "\n"


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", default=VERSION)
    parser.add_argument("--source", type=Path, help="Use a local boards.txt")
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    if not re.fullmatch(r"\d+\.\d+\.\d+", args.version):
        parser.error("Specify a stable release version")
    if args.source:
        data = args.source.read_text(encoding="utf-8")
    else:
        url = f"https://raw.githubusercontent.com/espressif/arduino-esp32/{args.version}/boards.txt"
        with urlopen(url, timeout=90) as response:
            data = response.read().decode("utf-8")
    content = generate(data, args.version)
    if args.check:
        if content != OUTPUT.read_text(encoding="utf-8"):
            raise SystemExit("Catalog mismatch. Regenerate with tools/esp32.py and review the diff.")
    else:
        OUTPUT.write_text(content, encoding="utf-8")
    print(f"Arduino-ESP32 {args.version}, {len(content.splitlines()) - 1} selectable boards")
