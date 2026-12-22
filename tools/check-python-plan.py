"""Stress the maximum deployment plan and stale-review refusal without a port."""
import argparse
import hashlib
import json
from pathlib import Path
from statistics import median
import subprocess
import tempfile
from time import perf_counter


def check(program, root):
    names = ["main.py"] + [f"lib/module_{i:02}.py" for i in range(63)]
    (root / "lib").mkdir()
    for name in names:
        (root / name).write_bytes(b"#" + b"x" * 31248 + b"\n")

    def run(*args, success=True):
        result = subprocess.run([program, *args, "--project", root], capture_output=True, timeout=60)
        if (result.returncode == 0) != success:
            raise RuntimeError((args, result.stdout[-500:], result.stderr[-500:]))
        return json.loads(result.stdout) if success else result.stderr + result.stdout

    durations = []
    first = None
    for _ in range(5):
        start = perf_counter()
        plan = run("call", "micropython_plan", "{}")
        durations.append(perf_counter() - start)
        if first is None:
            first = plan
        assert plan == first
    assert plan["bytes"] == 2_000_000
    assert len(plan["files"]) == 64
    assert plan["files"][-1]["path"] == "main.py"
    for item in plan["files"]:
        assert item["sha256"] == hashlib.sha256((root / item["path"]).read_bytes()).hexdigest()
    assert run("build")["success"]
    (root / "lib/module_00.py").write_text("pass\n")
    error = run("build", "--upload", "--port", "no-device", "--usb-id", "test-only",
                "--sha256", plan["sha256"], success=False)
    assert b"micropython_plan" in error, error[-500:]
    (root / "extra.py").write_text("pass\n")
    assert b"64" in run("call", "micropython_plan", "{}", success=False)
    print(f"64 files / 2 MB, median CLI plan {median(durations) * 1000:.1f} ms over five runs")
    print("Syntax, stable hashes, changed content refusal and 65-file rejection passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="kiln plan ") as tmp:
        check(args.binary.resolve(), Path(tmp))
