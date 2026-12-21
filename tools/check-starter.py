"""Check a packaged distribution with a clean private Arduino data directory."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

program = Path(sys.argv[1]).resolve()
kit = program.parent / "starter"
assert (kit / "manifest.json").is_file(), "Missing starter kit"
manifest = json.loads((kit / "manifest.json").read_text(encoding="utf8"))
assert (kit / "RUST-NOTICES.txt").stat().st_size > 0
for library in ["Stepper", "LiquidCrystal"]:
    assert (kit / "user/libraries" / library / "LICENSE.txt").is_file()


def build(sketch, board, env, timeout):
    result = subprocess.run([program, "build", "--project", sketch, "--clean",
                             "--fqbn", board], env=env, timeout=timeout,
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    if result.returncode:
        raise RuntimeError(result.stdout.decode("utf8", errors="replace"))
    assert json.loads(result.stdout)["success"]


with tempfile.TemporaryDirectory(prefix="offline starter ") as tmp:
    root = Path(tmp)
    env = {key: value for key, value in os.environ.items() if not key.startswith("ARDUINO_")}
    env["KILN_STARTER_HOME"] = str(root / "home")
    if os.name == "nt":
        # The packaged tools must resolve their own compiler, uploader and
        # libraries even when no Python or Arduino installation is on PATH.
        windows = Path(os.environ["SystemRoot"])
        env["PATH"] = str(windows / "System32")
    sketch = root / "Offline"
    sketch.mkdir()
    (sketch / "Offline.ino").write_text(
        "#include <Servo.h>\n#include <Wire.h>\n#include <ArduinoJson.h>\n"
        "void setup() { Serial.begin(115200); }\nvoid loop() { Serial.println(42); }\n"
    )
    build(sketch, "arduino:avr:uno", env, 600 if manifest.get("additional_cores") else 180)
    data = root / "home/arduino-v1/data"
    assert (data / "packages/arduino/hardware/avr/1.8.8").is_dir()
    if "python" in manifest:
        assert (data / "kiln-python/bin/python3").is_file()
    print("Packaged Uno toolchain and starter libraries passed.", flush=True)
    for core in manifest.get("additional_cores", []):
        assert core.startswith("esp32:esp32@"), core
        if os.name != "nt":
            runtime = data / "kiln-python/bin/python3"
            assert runtime.is_file(), "Missing private Python runtime for the Unix ESP32 recipes"
        (sketch / "Offline.ino").write_text(
            "void setup() { Serial.begin(115200); }\nvoid loop() { Serial.println(42); }\n"
        )
        for board in ("esp32", "esp32c3"):
            build(sketch, f"esp32:esp32:{board}", env, 600)
        print(f"Packaged {core} passed offline builds for ESP32 and ESP32-C3.", flush=True)
