"""Check every Kiln starter, diagnostic and failure status without touching a board."""
import argparse
import json
from pathlib import Path
import subprocess
import tempfile


def check(program, base):
    def call(project, tool, args=None, success=True):
        result = subprocess.run(
            [program, "call", tool, json.dumps(args or {}), "--project", project],
            capture_output=True, timeout=300,
        )
        if (result.returncode == 0) != success:
            raise RuntimeError((tool, result.stderr[-1000:], result.stdout[-1500:]))
        report = json.loads(result.stdout)
        if report.get("success", True) != success:
            raise RuntimeError(report)
        return report

    root = base / "Catalog"
    root.mkdir()
    (root / "Catalog.ino").write_text("void setup(){} void loop(){}")
    catalog = call(root, "component_catalog")
    if not catalog["templates"] or not catalog["components"]:
        raise RuntimeError("No templates or components")
    for template in catalog["templates"]:
        name = template["name"]
        source = call(root, "component_catalog", {"template": name})["source"]
        project = base / name
        project.mkdir()
        if name == "MicroPython":
            entry = project / "main.py"
            entry.write_text(source, encoding="utf8")
            call(project, "compile")
            entry.write_text("raise SystemExit(99)\n")
            call(project, "compile")  # Should parse without executing.
            (project / "lib").mkdir()
            module = project / "lib" / "motor.py"
            module.write_text("raise RuntimeError()")
            plan = call(project, "micropython_plan")
            assert [item["path"] for item in plan["files"]] == ["lib/motor.py", "main.py"]
            call(project, "compile")
            module.write_text("if :")
            call(project, "compile", success=False)
            module.write_text("pass")
            entry.write_text("if :\n")
            call(project, "compile", success=False)
        else:
            (project / f"{name}.ino").write_text(source, encoding="utf8")
            fqbn = "esp32:esp32:esp32" if name.startswith("ESP32") else "arduino:avr:uno"
            call(project, "compile", {"fqbn": fqbn})
        print("Passed", name, flush=True)
    report = call(root, "verify_matrix", {"targets": ["arduino:avr:uno", "missing:avr:none"]}, False)
    if not report["builds"][0]["success"] or not report["builds"][1].get("output"):
        raise RuntimeError(report)
    (root / "partitions.csv").write_text("app,app,ota_0,0x10000,1M\n")
    esp = call(root, "esp_report", {"serial": "rst:0x1\nboot"})
    if esp["reset"] != "rst:0x1" or esp["partitions"][0]["bytes"] != 1048576:
        raise RuntimeError(esp)
    print("Passed mixed matrix and partition report")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("program", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="Kiln bench ") as tmp:
        check(args.program.resolve(), Path(tmp))
