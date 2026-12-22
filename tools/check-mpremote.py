"""Exercise the real mpremote CLI parser and board helper on a fake transport."""
import json
import os
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
from unittest.mock import Mock, patch

import mpremote.main as cli
from test_mp_transaction import DATA, FILES, HELPER, TOKEN


def check():
    board = Path.cwd() / "device"
    board.mkdir()
    (board / "main.py").write_text("previous")

    def on_device(code):
        previous = Path.cwd()
        try:
            os.chdir(board)
            exec(code, {})
        finally:
            os.chdir(previous)

    state = Mock()
    state.run_repl_on_completion.return_value = False
    transport = state.transport
    transport.fs_exists.side_effect = lambda name: (board / name).exists()
    transport.fs_isdir.side_effect = lambda name: (board / name).is_dir()
    transport.fs_hashfile.return_value = None
    transport.fs_writefile.side_effect = lambda name, data, **kw: (board / name).write_bytes(data)
    transport.exec_raw_no_follow.side_effect = on_device
    transport.follow.return_value = (b"", b"")
    commands = {
        "connect": (lambda state, args: None, cli._COMMANDS["connect"][1]),
        "fs": cli._COMMANDS["fs"],
        "run": cli._COMMANDS["run"],
    }
    args = ["mpremote", "connect", "dummy", "run", "prepare.mpy.txt"]
    for i, (name, data) in enumerate(DATA.items()):
        Path(name).parent.mkdir(parents=True, exist_ok=True)
        Path(name).write_bytes(data)
        args.extend(["+", "fs", "cp", name, f":.kiln-transfer/{i}"])
    args.extend(["+", "run", "commit.mpy.txt"])
    for name, preparing in [("prepare", True), ("commit", False)]:
        Path(name + ".mpy.txt").write_text(
            f"files={json.dumps(FILES)}\ntoken='{TOKEN}'\npreparing={preparing}\n{HELPER}",
            encoding="utf8",
        )
    with (
        patch.object(cli, "load_user_config", return_value=SimpleNamespace(commands={})),
        patch.object(cli, "State", return_value=state),
        patch.object(cli, "do_disconnect"),
        patch.object(cli, "_COMMANDS", commands),
        patch.object(sys, "argv", args),
    ):
        if cli.main() or any((board / n).read_bytes() != data for n, data in DATA.items()):
            raise RuntimeError("MicroPython transaction failed")
    print("mpremote staged transfer and verification passed")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        previous = Path.cwd()
        try:
            os.chdir(tmp)
            check()
        finally:
            os.chdir(previous)
