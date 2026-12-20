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
assert (kit / "RUST-NOTICES.txt").stat().st_size > 0
for library in ["Stepper", "LiquidCrystal"]:
    assert (kit / "user/libraries" / library / "LICENSE.txt").is_file()
with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    env = dict(os.environ, KILN_STARTER_HOME=str(root / "home"))
    sketch = root / "Offline"
    sketch.mkdir()
    (sketch / "Offline.ino").write_text(
        "#include <Servo.h>\n#include <Wire.h>\n#include <ArduinoJson.h>\n"
        "void setup() { Serial.begin(115200); }\nvoid loop() { Serial.println(42); }\n"
    )
    result = subprocess.check_output([program, "build", "--project", sketch, "--clean",
                                      "--fqbn", "arduino:avr:uno"], env=env, timeout=180)
    assert json.loads(result)["success"]
    assert (root / "home/arduino-v1/data/packages/arduino/hardware/avr/1.8.8").is_dir()
    print("Packaged Uno toolchain and starter libraries passed.")
