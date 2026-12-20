"""Build an isolated Arduino starter kit for the current GitHub runner."""
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parent.parent
KIT = ROOT / "target" / "starter"
VERSION = "1.5.1"
PACKAGES = {
    ("Windows", "amd64"): ("Windows_64bit.zip", "fabe42e0eb04d00e776a66178299ff95a46c623dbc260f997e58fd514853dd40"),
    ("Linux", "x86_64"): ("Linux_64bit.tar.gz", "28a8e119c498a25607821c36cb2dc49e8463941b261a0d99091baa7bc692dd2b"),
    ("Darwin", "x86_64"): ("macOS_64bit.tar.gz", "c982e940027996bea9901050e95fae99c59c1dcfee54beedecaf28141e7bf2e7"),
    ("Darwin", "arm64"): ("macOS_ARM64.tar.gz", "cb952e8c1621c95ef5f1d17831c945e3d0ec5973f89c557a7ec8feb9c4f7d4c9"),
}
LIBS = ["Servo@1.2.2", "Stepper@1.1.3", "LiquidCrystal@1.0.7", "SD@1.3.0", "ArduinoJson@7.3.2", "ArduinoMqttClient@0.1.8"]
CORE = "arduino:avr@1.8.8"


def notices(kit):
    """Keep only public registry metadata and upstream licence text in packages."""
    libraries = kit / "user" / "libraries"
    lgpl = libraries / "Servo" / "LICENSE.txt"
    for folder in [libraries / "Stepper", libraries / "LiquidCrystal",
                   kit / "data/packages/arduino/hardware/avr" / CORE.split("@")[1]]:
        if not (folder / "LICENSE.txt").exists():
            shutil.copyfile(lgpl, folder / "LICENSE.txt")
    host = next(line.split()[1] for line in subprocess.check_output(
        ["rustc", "-vV"], text=True).splitlines() if line.startswith("host:"))
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", host],
        cwd=ROOT))
    output = ["Rust packages resolved for " + host + " (includes build and test dependencies)"]
    texts = {}
    for package in sorted(metadata["packages"], key=lambda p: (p["name"], p["version"])):
        if not (package["source"] or "").startswith("registry+"):
            continue
        name, version = package["name"], package["version"]
        output.append(f"{name} {version}   {package['license'] or 'see upstream'}   "
                      f"https://crates.io/crates/{name}/{version}")
        folder = Path(package["manifest_path"]).parent
        for file in sorted(folder.iterdir()):
            if file.is_symlink() or not file.is_file() or file.stat().st_size > 256000:
                continue
            if file.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE")):
                text = file.read_text(encoding="utf8", errors="replace").strip()
                if text and "\x00" not in text:
                    texts.setdefault(text, []).append(f"{name} {version} / {file.name}")
    for text, packages in texts.items():
        output.extend(["", "-" * 72, *packages, "", text])
    (kit / "RUST-NOTICES.txt").write_text("\n".join(output) + "\n", encoding="utf8")


def build(tmp):
    suffix, expected = PACKAGES[platform.system(), platform.machine().lower()]
    archive = tmp / f"arduino-cli_{VERSION}_{suffix}"
    url = f"https://github.com/arduino/arduino-cli/releases/download/v{VERSION}/{archive.name}"
    subprocess.run(["curl", "-fsSL", "--retry", "4", "--max-time", "180", "-o", archive, url], check=True)
    if hashlib.sha256(archive.read_bytes()).hexdigest() != expected:
        raise ValueError("Unexpected Arduino CLI digest")
    kit = tmp / "starter"
    shutil.unpack_archive(archive, kit)
    cli = kit / ("arduino-cli.exe" if os.name == "nt" else "arduino-cli")
    cli.chmod(0o755)
    data = kit / "data"
    env = {k: v for k, v in os.environ.items() if not k.startswith("ARDUINO_")}
    env.update(ARDUINO_DIRECTORIES_DATA=str(data), ARDUINO_DIRECTORIES_DOWNLOADS=str(tmp / "downloads"),
               ARDUINO_DIRECTORIES_USER=str(kit / "user"), ARDUINO_UPDATER_ENABLE_NOTIFICATION="false",
               ARDUINO_NETWORK_CONNECTION_TIMEOUT="45s")
    def run(*args):
        subprocess.run([cli, *args], check=True, env=env, cwd=tmp, timeout=900)
    run("version")
    run("core", "update-index")
    run("core", "install", CORE)
    run("lib", "update-index")
    run("lib", "install", *LIBS)
    run("compile", "--clean", "-b", "arduino:avr:uno", str(ROOT / "examples/Blink"))
    example = tmp / "Check"
    example.mkdir()
    includes = ["Wire", "SPI", "EEPROM", "Servo", "Stepper", "LiquidCrystal", "SD", "ArduinoJson", "ArduinoMqttClient"]
    (example / "Check.ino").write_text("".join(f"#include <{name}.h>\n" for name in includes) + "void setup(){}\nvoid loop(){}\n")
    run("compile", "--clean", "-b", "arduino:avr:uno", str(example))
    # The generated installation identifier and caches belong to this runner.
    (data / "inventory.yaml").unlink(missing_ok=True)
    for name in ("tmp", "internal", "staging"):
        if (data / name).is_dir():
            shutil.rmtree(data / name)
    catalog = json.loads((data / "library_index.json").read_text(encoding="utf8"))
    sources = [{k: lib.get(k) for k in ("name", "version", "url", "checksum", "website", "license")}
               for lib in catalog["libraries"] if lib["name"] + "@" + lib["version"] in LIBS]
    (kit / "manifest.json").write_text(json.dumps({"cli": url, "sha256": expected, "core": CORE,
        "libraries": sources}, indent=2),encoding="utf8")
    notices(kit)
    kit.rename(KIT)


if __name__ == "__main__":
    KIT.parent.mkdir(exist_ok=True)
    if KIT.exists():
        raise SystemExit(f"Use a clean build directory. Already exists: {KIT}")
    with tempfile.TemporaryDirectory(dir=KIT.parent) as folder:
        build(Path(folder))
