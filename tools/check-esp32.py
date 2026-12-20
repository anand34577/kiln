"""Compare Kiln with Arduino CLI and compile a pin-independent sketch. No uploads."""
import argparse
import json
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]


def check(binary, catalog_only=False):
    definitions = (ROOT / "crates/kiln-build/src/esp32.tsv").read_text(encoding="utf8")
    entries = [line.split("\t") for line in definitions.splitlines()[1:]]
    expected = {fqbn: (name, chip) for fqbn, name, chip in entries}
    chips = sorted({chip for _, chip in expected.values()})
    # The prefix has a space on purpose: the esp32 prelink hook used to hand a
    # spaced path to cmd, which ran the text before the space as the command.
    # The sketch, its build folder and, through this repository, the Arduino
    # data folder then all contain a space.
    with tempfile.TemporaryDirectory(prefix="kiln esp32 ") as directory:
        project = Path(directory) / "ESP32Info"
        project.mkdir()
        shutil.copyfile(ROOT / "examples/ESP32Info/ESP32Info.ino", project / "ESP32Info.ino")

        def run(*args):
            result = subprocess.run([binary, *args, "--project", project],
                                    stdout=subprocess.PIPE, timeout=900)
            if result.returncode:
                raise RuntimeError(result.stdout.decode(errors="replace")[-4000:])
            return json.loads(result.stdout)

        def call(tool, **args):
            return run("call", tool, json.dumps(args))

        boards = {}
        offset = 0
        while True:
            page = call("board_catalog", query="esp32", offset=offset)
            if page["warning"]:
                raise RuntimeError(page["warning"])
            for row in page["boards"]:
                if row["installed"] and row["core"] == "esp32:esp32":
                    boards[row["fqbn"]] = (row["name"], row["chip"])
            if page["next_offset"] is None:
                break
            assert page["next_offset"] > offset
            offset = page["next_offset"]
        if boards != expected:
            raise ValueError(f"Check installed Espressif version. Differences: "
                             f"{list(expected.items() ^ boards.items())[:8]}")
        print(f"{len(boards)} installed boards matched across {len(chips)} chip families", flush=True)
        if catalog_only:
            return
        for board in chips + ["esp32cam", "XIAO_ESP32C3"]:
            fqbn = f"esp32:esp32:{board}"
            options = call("board_options", fqbn=fqbn)["options"]
            assert options, fqbn
            if board == "esp32":
                speeds = next(m for m in options if m["option"] == "UploadSpeed")
                assert any(v["value"] == "115200" for v in speeds["values"])
                fqbn += ":UploadSpeed=115200"
            result = run("build", "--fqbn", fqbn, "--clean")
            assert result["success"], result
            for suffix in (".elf", ".ino.bin"):
                assert any(f.endswith(suffix) and Path(f).stat().st_size > 0
                           for f in result["artifacts"]), result["artifacts"]
            print(f"{fqbn} passed with {len(options)} menus and ELF + application BIN", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--catalog-only", action="store_true")
    args = parser.parse_args()
    check(args.binary.resolve(), args.catalog_only)
