# MCP and agent guide

Kiln exposes 37 tools and 4 prompts over MCP. The same tools serve the built-in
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
| Read | `overview`, `outline`, `find_symbol`, `check_pins`, `memory_report`, `explain_error`, `decode_crash`, `doctor`, `project_info`, `list_files`, `read_file`, `search_code`, `get_diagnostics`, `get_build_log`, `get_size_report`, `board_catalog`, `board_options`, `library_search`, `list_examples`, `list_boards`, `list_ports`, `serial_read` | Allowed |
| Write | `write_file`, `create_file`, `edit_file`, `select_board`, `select_port`, `compile`, `verify_matrix`, `debug_avr`, `serial_open`, `serial_close` | Allowed inside the configured workspace/tool model |
| Dangerous | `upload`, `install_package`, `test_project`, `serial_write`, `delete_file` | Refused unless explicitly allowed |

`install_package` and `test_project` are dangerous because the first changes the shared
Arduino installation and the second can replace the firmware on a connected board.

### Board support and packages

| Tool | Arguments | What it does |
| --- | --- | --- |
| `board_catalog` | `query`, `offset`, `limit` | Searches built-in and installed boards by name, FQBN or chip. Use `next_offset` until null. Pages contain up to 100 boards, with `installed`, `core` and ESP32 `chip` metadata where known. Check `warning` for discovery errors. |
| `board_options` | `fqbn` | Runs `arduino-cli board details` and returns the configuration menus, so a Nano can be asked for its processor. Falls back on the selected board. |
| `library_search` | `query` | Without a query, lists installed libraries. With one, searches the installed library index. |
| `list_examples` | `query`, `example` | Finds installed library examples. Pass `example: Library/Name` to read that sketch. |
| `install_package` | `kind` (`library`\|`core`), `name` | Installs a library or board core, including compiler tools. Appending `@version` pins it. |
| `verify_matrix` | `targets` (1 to 12) | Compiles each FQBN or PlatformIO environment in turn, without uploading, and returns one row per target. |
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

### Serial and devices

`serial_open` is a write-level tool, so a trusted agent can open a port and then use
`serial_read`; expose the server only to agents you intend to trust with that access.
`serial_write` sends bytes and is refused unless allowed.

Allow a dangerous tool by repeating `--allow`:

```bash
kiln mcp --stdio --project /absolute/path/to/project \
  --allow upload --allow install_package
```

There is no interactive approval prompt in the standalone server. Omitting `--allow` is the
safe default.

### PlatformIO is a separate gate

MCP `compile` approval does not override the PlatformIO package-installation setting. PlatformIO build-like calls fail before starting `pio` until the user enables `platformio_allow_package_installs` in Kiln Settings and restarts the relevant processes. This prevents a normal write-level compile from silently downloading global packages.

## Workspace limits

- File tools resolve paths relative to the canonical project root.
- Absolute paths, `..` traversal, and existing symlink escapes are rejected.
- UTF-8 file reads are capped at 2,000,000 bytes.
- Code search returns at most 500 matches per call and defaults to 100.
- Build output returned by tools is bounded to 32,768 characters with UTF-8-safe truncation.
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
