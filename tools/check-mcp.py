"""Exercise the real Kiln stdio server with Blink and the AVR simulator."""
import argparse
import asyncio
import json
from pathlib import Path
import shutil
import tempfile


async def check(program, project):
    process = await asyncio.create_subprocess_exec(
        program, "mcp", "--stdio", "--project", project,
        stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE,
        limit=4 * 1024 * 1024,
    )
    sequence = 0

    async def request(method, params, notify=False):
        nonlocal sequence
        sequence += 1
        message = {"jsonrpc": "2.0", "method": method, "params": params}
        if not notify:
            message["id"] = sequence
        process.stdin.write(json.dumps(message).encode() + b"\n")
        await process.stdin.drain()
        if notify:
            return
        while line := await process.stdout.readline():
            reply = json.loads(line)
            if reply.get("id") == sequence:
                if "error" in reply:
                    raise RuntimeError(reply["error"])
                return reply["result"]
        raise RuntimeError(f"Kiln closed stdout during {method}")

    async def call(name, **arguments):
        result = await request("tools/call", {"name": name, "arguments": arguments})
        if result.get("isError"):
            raise RuntimeError(result["content"])
        return result["structuredContent"]

    try:
        await request("initialize", {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "kiln-check", "version": "1"},
        })
        await request("notifications/initialized", {}, notify=True)
        tools = await request("tools/list", {})
        names = {tool["name"] for tool in tools["tools"]}
        expected = {"component_catalog", "bench_profile", "serial_suite", "esp_report",
                    "debug_context", "micropython_plan", "inspect_release", "restore_release"}
        if not expected.issubset(names):
            raise RuntimeError(expected - names)
        if (project / "main.py").exists():
            preview = await call("micropython_plan")
            assert [f["path"] for f in preview["files"]] == ["lib/pins.py", "main.py"]
            assert (await call("compile"))["success"]
            denied = await request("tools/call", {"name": "upload", "arguments": {
                "port": "unavailable", "sha256": preview["sha256"]}})
            assert denied.get("isError") and "approval" in str(denied).lower()
            print("MicroPython plan, syntax and upload denial passed.")
            return
        catalog = await call("component_catalog", query="LCD", template="DisplayCounter")
        if "LiquidCrystal" not in catalog["source"]:
            raise RuntimeError(catalog)
        profile = await call("bench_profile")
        if "pins" not in profile or "commands" in profile:
            raise RuntimeError("Unexpected bench profile fields")
        esp = await call("esp_report", serial="rst:0x1\nboot")
        if esp["reset"] != "rst:0x1":
            raise RuntimeError(esp)
        denied = await request("tools/call", {"name": "restore_release", "arguments": {}})
        if not denied.get("isError") or "approval" not in str(denied).lower():
            raise RuntimeError(denied)
        build = await call("compile", fqbn="arduino:avr:uno")
        if not build["success"] or build["target"] != "arduino:avr:uno":
            raise RuntimeError(build)
        context = await call("debug_context", serial="untrusted device output")
        if not context["last_build"]["success"]:
            raise RuntimeError(context)
        await call("debug_avr", action="start")
        blink = await call("debug_avr", action="run", expect="led:1", cycles=16000000)
        if not blink["success"] or not blink["matched"] or "led:1" not in blink["serial"]:
            raise RuntimeError(blink)
        miss = await call("debug_avr", action="run", expect="impossible", cycles=1000)
        if miss["success"] or miss["matched"] or miss["reason"] != "cycle limit":
            raise RuntimeError(miss)
        await call("debug_avr", action="stop")
        print("Blink compiled for Uno. Serial match and cycle limit both passed.")
    finally:
        process.stdin.close()
        try:
            await asyncio.wait_for(process.wait(), 5)
        except asyncio.TimeoutError:
            process.kill()
            await process.wait()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("program", type=Path, help="Path to the Kiln executable")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="kiln mcp ") as tmp:
        project = Path(tmp) / "Blink"
        project.mkdir()
        source = Path(__file__).resolve().parents[1] / "examples/Blink/Blink.ino"
        shutil.copyfile(source, project / source.name)
        asyncio.run(asyncio.wait_for(check(args.program.resolve(), project), 180))

        project = Path(tmp) / "MicroPython"
        (project / "lib").mkdir(parents=True)
        (project / "main.py").write_text("import pins")
        (project / "lib/pins.py").write_text("raise RuntimeError()")
        asyncio.run(asyncio.wait_for(check(args.program.resolve(), project), 60))
