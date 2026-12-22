"""Exercise signed PlatformIO archives through the real Kiln CLI without a device."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
FIXTURES = (
    ("esp32-c3", "c3", "esp32-c3-devkitm-1", "espressif32@6.9.0",
     ("bootloader.bin", "partitions.bin", "firmware.bin")),
    ("stm32", "f103", "blackpill_f103c8", "ststm32@12.1.1", ("firmware.bin",)),
)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def check(binary, folder, build):
    signers = folder / "trusted"
    key = folder / "temporary"
    subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", key], check=True)
    signers.write_text("firmware " + key.with_suffix(".pub").read_text(), encoding="utf8")
    env = dict(os.environ, KILN_FIRMWARE_SIGNERS=str(signers))

    def inspect(expected):
        result = subprocess.run(
            [binary, "call", "inspect_release", '{"path":"release"}', "--project", project],
            env=env, capture_output=True, timeout=45,
        )
        if (result.returncode == 0) != expected:
            raise RuntimeError((result.stdout[-500:], result.stderr[-500:]))
        if expected:
            report = json.loads(result.stdout)
            assert report["signature_verified"] and report["files"] == hashes
            assert report["target"] == name and report["platformio"]["board"] == board

    for fixture, name, board, platform, images in FIXTURES:
        project = folder / fixture
        shutil.copytree(ROOT / "crates/kiln-build/tests/fixtures" / fixture, project,
                        ignore=shutil.ignore_patterns(".pio", ".kiln"))
        ini = project / "platformio.ini"
        if build:
            subprocess.run(["pio", "run", "-d", project, "-j", "2"], check=True, timeout=900)
            source = project
        else:
            source = Path(os.environ["KILN_C3_PROJECT" if name == "c3" else "KILN_STM_PROJECT"])
            if (source / "platformio.ini").read_text() != ini.read_text():
                raise ValueError(f"Unexpected fixture configuration for {name}")
        release = project / "release"
        release.mkdir()
        for image in images:
            shutil.copyfile(source / ".pio/build" / name / image, release / image)
        hashes = {image: digest(release / image) for image in images}
        manifest = release / "manifest.json"
        manifest.write_text(json.dumps({
            "target": name, "version": "1.0.0", "sha256": hashes,
            "platformio": {"environment": name, "board": board, "platform": platform,
                           "config_sha256": digest(ini)},
        }), encoding="utf8")
        inspect(False)
        subprocess.run(["ssh-keygen", "-Y", "sign", "-n", "kiln-firmware", "-f", key, manifest],
                       check=True)
        inspect(True)
        original = manifest.read_bytes()
        manifest.write_bytes(original + b" ")
        inspect(False)
        manifest.write_bytes(original)
        image = release / images[-1]
        image.write_bytes(image.read_bytes() + b"changed")
        inspect(False)
        print(f"{board} accepted signed bytes and refused missing signatures and modified releases")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--build", action="store_true", help="Build isolated PlatformIO fixtures")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="kiln review ") as temp:
        check(args.binary.resolve(), Path(temp), args.build)
