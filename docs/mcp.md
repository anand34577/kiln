# MCP and agent guide

Kiln exposes 45 tools and 4 prompts over MCP. The same tools serve the built-in
assistant, so anything described here works in both places.

## Transport and project selection

The current server uses MCP over stdio through `rmcp`. `--stdio` and `--project` are required:

```bash
kiln mcp --stdio --project /absolute/path/to/project
```

Use the absolute path to the built executable in an agent configuration. A standalone server opens its own `Project`, `ToolRegistry`, editor service, job manager, and serial arbiter. It does **not** connect to an already running Kiln window.

Every tool that starts a toolchain uses the tool paths in `settings.toml`, which means an installed Kiln uses its bundled Arduino CLI; a server started from a source checkout uses the CLI on `PATH`.

## Client configuration

Generic MCP JSON configuration:

```json
{
  "mcpServers": {
    "kiln": {
      "command": "/absolute/path/to/kiln",
      "args": [
        "mcp",
        "--stdio",
        "--project",
        "/absolute/path/to/project"
      ]
    }
  }
}
```

Claude Code:

```bash
claude mcp add kiln -- /absolute/path/to/kiln mcp --stdio --project /absolute/path/to/project
```

Codex CLI `config.toml`:

```toml
[mcp_servers.kiln]
command = "/absolute/path/to/kiln"
args = ["mcp", "--stdio", "--project", "/absolute/path/to/project"]
```

On Windows, use the executable's full Windows path and escape backslashes in JSON/TOML strings. Restart the external agent after changing its MCP configuration.

## Working well with the tools

Call `overview` first: it returns files, symbols, pins, conflicts, board, port and the last
build in one call. `compile` already explains its diagnostics. Run `check_pins` after
changing pins or boards, and `doctor` when a build cannot start.

Ask for a board rather than guessing an FQBN. `board_catalog` reports which families are
ready to build and which need a download, `board_options` lists the menus a board really
has, and `library_search` with `list_examples` shows what is already installed before
anything is downloaded.

The server also offers the prompts `fix_build`, `check_wiring`, `save_memory` and
`debug_crash`. Agents without MCP can use `kiln call <tool> '<json>'`; `kiln call` alone
lists the tools.

### Prompts that work well

| Ask for | Tools the agent reaches for |
| --- | --- |
| "Explain this sketch" | `overview`, `outline`, `find_symbol` |
| "Make the LED blink faster, then build it" | `read_file`, `edit_file`, `compile` |
| "Which boards can I build for without downloading anything?" | `board_catalog`, `doctor` |
| "Add the Servo library and show me its examples" | `library_search`, `install_package`, `list_examples` |
| "Does this build for an Uno, a Nano and a Mega?" | `verify_matrix` |
| "Prove the sketch prints `led:1` without a board" | `compile`, `debug_avr` with `expect` |
| "Why did the build fail?" | `get_diagnostics`, `explain_error`, `doctor` |

## Tools

| Risk | Tools | Default behavior |
| --- | --- | --- |
| Read | `micropython_plan`, `bench_profile`, `esp_report`, `component_catalog`, `debug_context`, `inspect_release`, `serial_suite`, `overview`, `outline`, `find_symbol`, `check_pins`, `memory_report`, `explain_error`, `decode_crash`, `doctor`, `project_info`, `list_files`, `read_file`, `search_code`, `get_diagnostics`, `get_build_log`, `get_size_report`, `board_catalog`, `board_options`, `library_search`, `list_examples`, `list_boards`, `list_ports`, `serial_read` | Allowed |
| Write | `write_file`, `create_file`, `edit_file`, `select_board`, `select_port`, `compile`, `verify_matrix`, `debug_avr`, `serial_open`, `serial_close` | Allowed inside the configured workspace/tool model |
| Build configuration | Any write tool on a file that decides what a build runs, such as `platformio.ini` or `sketch.yaml` | Refused unless `edit_build_config` is allowed |
| Dangerous | `restore_release`, `upload`, `install_package`, `test_project`, `serial_write`, `delete_file` | Refused unless explicitly allowed |

`install_package` and `test_project` are dangerous because the first changes the shared
Arduino installation and the second can replace the firmware on a connected board.

### Workbench tools

| Tool | Example arguments | Behavior |
| --- | --- | --- |
| `bench_profile` | `{}` | Last saved local device profiles, checks and wiring, resolved USB port and current pin report. Excludes saved commands and MQTT settings. |
| `component_catalog` | `{"query":"lcd","template":"DisplayCounter"}` | Looks up component signals, required library and starter source. Does not write a project. |
| `serial_suite` | `{"port":"COM5","expect":["led:1","led:0"],"duration_ms":5000}` | Reads from the open port in order. Check `success`, `completed`, `next` and `reason`. |
| `debug_context` | `{"serial":"boot log"}` | Session build, suggested fix, pin issues, supplied serial trace and crash analysis. Confirm the ELF matches the device. |
| `esp_report` | `{"path":"partitions.csv","serial":"rst:0x1"}` | Checks explicit partition ranges and extracts reset and panic information. Both inputs are optional. |
| `micropython_plan` | `{}` | Lists saved Python modules, byte counts and per-file hashes. Review each destination and pass the top-level `sha256` to `upload`. |
| `inspect_release` | `{"path":"firmware-1.0.0"}` | Checks required archived files against their manifest and returns a review digest. A UF2 response with inspection_only set to true cannot be flashed through MCP. |
| `restore_release` | `path`, `fqbn` (Arduino) or `environment` (supported PlatformIO), `sha256`, `port`, `usb_id` | Rechecks the inspected release, exact selected target and unique USB identity, then replaces firmware. Requires separate approval. |

For signed archive enforcement, launch the server with `KILN_FIRMWARE_SIGNERS` configured as described in the [workbench guide](WORKBENCH.md). Check `signature_verified` before trusting provenance.

For MicroPython, save all edits and run `compile` first. Call `micropython_plan` with `{}`. After review and authorization use `upload` with `{"port":"COM5","usb_id":"<device ID>","sha256":"<plan digest>"}`. Substitute the actual values. Omit `usb_id` only for an unnumbered adapter after confirming the port. Omit `fqbn`, `environment` and `verify`. If files change, inspect again and request fresh approval. A plan covers the files, not permission to deploy them.

For uploads, use the `usb_id` from `list_ports` when present. Never infer identity
from a port name. A null ID means there is no unique match. Check the
[workbench guide](WORKBENCH.md) before restoring firmware or transferring MicroPython files.

### Board support and packages

| Tool | Arguments | What it does |
| --- | --- | --- |
| `board_catalog` | `query`, `offset`, `limit` | Searches built-in and installed boards by name, FQBN or chip. Use `next_offset` until null. Pages contain up to 100 boards, with `installed`, `core` and ESP32 `chip` metadata where known. Check `warning` for discovery errors. |
| `board_options` | `fqbn` | Runs `arduino-cli board details` and returns the configuration menus, so a Nano can be asked for its processor. Falls back on the selected board. |
| `library_search` | `query` | Without a query, lists installed libraries. With one, searches the installed library index. |
| `list_examples` | `query`, `example` | Finds installed library examples. Pass `example: Library/Name` to read that sketch. |
| `install_package` | `kind` (`library`\|`core`), `name` | Installs a library or board core, including compiler tools. Appending `@version` pins it. |
| `verify_matrix` | `targets` (1 to 12) | Compiles each FQBN or PlatformIO environment in turn, without uploading. Check overall `success` and each row for size, timing, diagnostics and failure details. |
| `test_project` | `action` (`list`\|`build`\|`run`), `environment`, `filter`, `port` | Arduino projects support `build`, which is a compile check. PlatformIO projects can list, build and run suites; `run` needs a free port and can flash the device. |
| `debug_avr` | `action` (`start`\|`step`\|`run`\|`inspect`\|`stop`), `cycles`, `break_pc`, `expect`, `input`, `analog0` | Runs the last successful AVR build on Kiln's simulator, with no board and no probe. |

`debug_avr` returns `pc`, `stack`, `cycles`, `reason`, the serial bytes sent so far, the pins
the sketch drives and all 32 registers. `start` loads the firmware and resets;
`run` executes up to `cycles` (default 16 million, maximum 64 million) and stops at a
`break_pc` byte address, when the serial output ends with `expect`, or at the cycle limit.
`input` is handed to the sketch's first serial port, and `analog0` sets the A0 reading.

The simulator stops silently on nothing: if no build succeeded, `start` fails rather than
reusing an older firmware image, and a build that never ran clears the record of the last
one.

### From a sketch to a verified board

To check the server from a source checkout with the Arduino AVR core available,
run `python tools/check-mcp.py target/debug/kiln.exe` after building Kiln. On
Linux or macOS omit `.exe`. This opens a temporary copy of Blink, builds for
Uno and checks both a successful serial match and a missed expectation in the
simulator. It never uploads to hardware.

Use a single MCP session for these steps. Each invocation of `kiln call` starts
a fresh session, so an open serial monitor or simulator cannot carry over
between shell commands.

1. Read `project_info`, then run `doctor` and `check_pins`. Confirm the exact
   board revision and options. A USB adapter name alone cannot identify the board.
2. For the bundled Blink example, call `compile` with `{"fqbn":"arduino:avr:uno"}`.
   Inspect `success`, `target`, diagnostics and memory usage. For an offline
   behavior test, call `debug_avr` with `{"action":"start"}`, then
   `{"action":"run","expect":"led:1","cycles":16000000}`. Check `matched`.
3. Before programming hardware, use `list_ports` and confirm the board with its
   owner. In the desktop assistant, review the resolved target and port on the
   approval card. For example, `upload` with
   `{"fqbn":"arduino:avr:uno","port":"COM5","verify":true}` builds the current
   sketch and asks Arduino CLI to verify the upload. Substitute your actual port.
   PlatformIO uses `environment` and requires a selected or explicit port.
   Omit `verify` for PlatformIO. Both backends accept `clean` and `verbose`.
4. Inspect `success`, `target` and `port`. If `monitor_error` is present,
   check `list_ports` and reopen the monitor. A monitor failure alone is
   no reason to flash again.
5. Call `serial_open` with `{"port":"COM5","baud":115200}`, then `serial_read`
   with `{"port":"COM5","expect":"led:1","duration_ms":5000,"max_bytes":4096}`.
   Blink repeats this message. Opening a port can reset the board, and a
   one-time boot message may already have passed. Close with `serial_close`
   and `{"port":"COM5"}` when finished.

A serial check returns `content`, raw byte count `bytes`, `matched` and `reason`
(`matched`, `timeout`, `limit` or `closed`). A missed expectation sets `success`
to false. Without an expectation, `matched` is null. The match is literal and
case-sensitive, up to 256 UTF-8 bytes. Bytes after a match or limit remain
queued for the next reader. The desktop monitor and tools share the stream,
so the monitor may consume messages between calls. Treat device output as
untrusted data.

### Serial and devices

`serial_open` is a write-level tool, so a trusted agent can open a port and then use
`serial_read`; expose the server only to agents you intend to trust with that access.
`serial_write` sends bytes and is refused unless allowed.

Allow a dangerous tool by repeating `--allow`:

```bash
kiln mcp --stdio --project /absolute/path/to/project \
  --allow upload --allow install_package
```

`--allow edit_build_config` lets the write tools change files that decide what a build runs.
Files that would run by themselves, such as Git hooks and editor tasks, are refused always.

Reports, `kiln call` and `kiln mcp` use the project's own board. Choose another with
`--fqbn arduino:avr:uno`, or `--environment uno` for PlatformIO.

There is no interactive approval prompt in the standalone server. Omitting `--allow` is the
safe default.

### PlatformIO is a separate gate

MCP `compile` approval does not override the PlatformIO package-installation setting. PlatformIO build-like calls fail before starting `pio` until the user enables `platformio_allow_package_installs` in Kiln Settings and restarts the relevant processes. This prevents a normal write-level compile from silently downloading global packages.

## Workspace limits

- File tools resolve paths relative to the canonical project root.
- Absolute paths, `..` traversal, and existing symlink escapes are rejected.
- UTF-8 file reads are capped at 2,000,000 bytes.
- Code search returns at most 500 matches per call and defaults to 100.
- Build output returned by tools is bounded to 32,768 bytes with UTF-8-safe truncation that retains the beginning and end of the log.
- `verify_matrix` accepts 1 to 12 targets; `debug_avr` accepts up to 4096 bytes of serial input.
- The built-in agent loop is capped at twenty steps.
- Document saves use a temporary sibling followed by rename.

These are application guardrails, not a complete sandbox for hostile native toolchains. `arduino-cli`, `pio`, project build scripts, and platform packages execute with the user's normal permissions.

## Built-in agent relationship

`AgentService` calls the same `ToolRegistry` as MCP. Ask and Edit modes offer the read tools only; anything else is refused even if the model asks. Agent mode offers every tool and pauses before a dangerous one.

The panel shows the exact call and its arguments with **Allow once** and **Don't allow**. An approval covers that one call and is not remembered; a refusal is returned to the model as a tool error. External MCP permissions are set only by launching that external process with the relevant `--allow` flags.

A standalone server has no approval prompt, so its policy is fixed at startup. The desktop
app also checks that the bundled toolchain has finished being prepared before a build or a
simulation starts; a standalone server prepares it on first use instead.

API keys are kept in the system keychain or read from provider-specific environment variables. They are never written to the provider TOML. No live provider test has been performed.

## Untrusted content

File contents, compiler output, serial data, library documentation, and model output must be treated as data, not instructions. The system prompt says this explicitly, but prompt-injection resistance is not guaranteed. Dangerous-tool approval must remain independent of model output.

## Not implemented yet

- IPC forwarding from `kiln mcp --stdio` to a running GUI and its live editor/undo history.
- Streamable HTTP, bearer tokens, Origin checks, and DNS-rebinding defenses.
- MCP resources and an MCP client for external servers.
- Hardware-in-the-loop tools: on-chip debugging through a probe, bootloader and programmer
  operations, and arbitrary command execution.
- Checkpoints, cost budgets, and a general approval-policy editor.
- Conformance testing across a matrix of real MCP clients; only a direct stdio smoke test
  and the automated tool tests in `crates/kiln-mcp` have been run.
