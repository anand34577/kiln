# Architecture

## Current process model

Kiln is one desktop process plus the external tools it invokes. It does not yet run an `arduino-cli` gRPC daemon.

```text
Desktop UI                 CLI                 External MCP client
    |                       |                       |
    |                       |                       | stdio
    v                       v                       v
    +-------------------- ToolRegistry <------------+
    |                       |
    |                       v
    |                 BuildBackend / SerialService
    |                       |
    +---- direct build ----+                       Built-in AgentService
                            |                               |
                            v                               v
                     CLI / pio / Python             same ToolRegistry
```

The GUI Verify/Upload buttons call a build backend directly after the user clicks them. The built-in agent and MCP server share `ToolRegistry`, so file sandboxing and tool approvals are consistent between those two entry points. The standalone MCP process has its own project/editor state; it does not forward edits into an open GUI yet.

## Workspace crates

| Crate | Responsibility |
| --- | --- |
| `kiln-app` | `eframe` application, docked views, themes, native dialogs, CLI parsing, and Tokio runtime wiring |
| `kiln-core` | Event bus, bounded jobs and cancellation, and TOML settings |
| `kiln-project` | Project detection, canonical workspace paths, file APIs, rope documents, undo/redo, and the single-writer editor service |
| `kiln-build` | Backend trait, direct subprocess runner, Arduino, PlatformIO and MicroPython adapters, diagnostics, size reports, and artifacts |
| `kiln-insight` | Read-only analysis: symbols and references, pins, memory by symbol, build-message explanations, ESP crash decoding |
| `kiln-git` | Status, diffs, staging, commits, branches and history through the `git` program |
| `kiln-lsp` | Language server client: JSON-RPC over stdio, position encodings, one request kind per editor feature |
| `kiln-debug` | GDB through its machine interface: breakpoints, stepping, frames, variables |
| `kiln-sim` | ATmega328P and ATmega2560 simulator that speaks the GDB remote protocol |
| `kiln-plugin` | WebAssembly sandbox, manifests and digests of plugins |
| `kiln-serial` | Port enumeration, serial workers, monitor sessions, same-port arbiter, and plot parsing/buffering |
| `kiln-terminal` | Pseudo terminal session, VT100 screen model, terminal query replies, key encoding, and the xterm palette |
| `kiln-mcp` | Tool schemas, approval policy, shared tool registry, and `rmcp` stdio server |
| `kiln-agent` | Provider configuration, HTTP chat clients, Ask/Edit/Agent modes, and the bounded tool loop |

Only `kiln-app` contains GUI code. The other crates can be tested headlessly.

## Insight

`kiln-insight` takes text and bytes and returns plain data. It has no I/O beyond the
firmware file it is given, no UI and no toolchain, so one implementation answers the
window, `kiln pins|memory|explain|doctor`, the built-in agent and MCP. `ToolRegistry`
supplies the project's files, the selected board and the last firmware.

In the window, `insight.rs` runs it on worker tasks. A change to the text, the open files or
the board starts a new pass after a short pause, and results carry an epoch so that those of
a closed project are dropped. Build diagnostics move with the lines the user inserts or
removes until the next build.

## Desktop shell

`kiln-app` owns the window. `main.rs` creates an undecorated viewport with a minimum of 940 x 620 logical points and a generated icon, and `app.rs` stacks the shell as panels: title bar, command bar, activity rail, sidebar, editor, docked output, assistant, and status bar. `titlebar.rs` draws the drag region and the window buttons and performs edge hit testing, because the platform no longer supplies either. The compact breakpoint is measured from the frame being drawn, not from cached state, so the first frame is already correct.

Everything the shell needs from the rest of the system still arrives as `Command`/`Event` traffic through the job manager; the chrome layer has no toolchain knowledge.

## Build backends

`BuildBackend` defines detection, targets, build, upload, clean, debug-launch metadata, compile-database generation, and language-server launch metadata. The registry selects Arduino, PlatformIO or MicroPython from the project kind. Desktop and standalone registries use an OS advisory lock on .kiln/build.lock for project builds. Failure to acquire it stops the second build. The lock applies only to cooperating Kiln operations on the same project. A separate per-user advisory lock reserves a port across cooperating Kiln projects and processes. The serial worker drops it after closing the port. Uploaders and hardware test processes retain their lease through the operation.

### MicroPython

A main.py folder without platformio.ini or a sketch selects the MicroPython backend. The desktop and MCP share a bounded, ordered snapshot. A SHA-256 over the paths and individual digests binds approval to the exact files. The backend recollects the snapshot under the project lock and checks the staged bytes with isolated host Python. The mpremote transport runs a bundled helper on the board, copies to numbered staging paths, verifies hashes and promotes files with a pending marker and backups. On a handled failure the helper attempts rollback. An interrupted transaction can resume recovery with the identical plan. There is no C++ compilation database for this backend.

### Arduino

- Runs `arduino-cli` directly with argument arrays, not through a shell.
- Uses a project-local `.kiln/build` directory and validates that it stays inside the canonical project root.
- Supports compile, upload, clean, target listing, debug-info metadata, and compilation-database generation.
- Parses GCC/Clang diagnostics and attempts to map generated `.ino.cpp` locations back to source files through `#line` directives. Complex multi-tab mappings still need broader tests.

### PlatformIO

Archived recovery is a separate path. It compares an allowlisted AVR, ESP32-C3 or STM32 recipe and the original configuration digest during inspection and again under the lock. It generates a temporary project without project sources, custom board definitions or project hooks. The no-build operation uses a private build directory with automatic cleaning disabled. Any error stops recovery. The C3 path supplies a bundled PlatformIO pre-script for reviewed auxiliary images. The normal build path below can compile current sources. The desktop Pico path exclusively creates a UF2 file after a separate drive selection and confirmation. It is unavailable over MCP. An optional external OpenSSH allowed signers policy covers the exact manifest bytes in all inspection and recovery paths.

- Reads `[env:...]` names without evaluating interpolation or executing project code.
- Runs `pio run --project-dir ...` for build, upload, clean, and compile-database operations.
- Uses `.pio/build/<environment>` for artifact reporting.
- Blocks build-like operations until `platformio_allow_package_installs` is explicitly enabled, because `pio` may install global packages as a side effect.

## Editor and file safety

All user, agent, formatter, and MCP edits are intended to pass through `EditorService`. Documents use `ropey::Rope`; edits validate UTF-8 byte boundaries and maintain undo/redo snapshots. Saves write a sibling temporary file and rename it over the destination.

The desktop widget uses an `egui::TextEdit` backed by a `String` with lexical C/C++ highlighting and line numbers positioned from text layout. Documents retain at most 256 undo snapshots. A save checks the last known disk contents before replacing an open document. This check cannot prevent a concurrent write during the final rename. The rope document model is not yet a high-performance syntax-highlighting editor surface.

`Project` canonicalizes its root with `dunce` and rejects absolute paths, parent traversal, and existing symlink escapes. New-file writes validate each existing ancestor before creating missing directories. These checks reduce accidental workspace escapes but are not a security boundary against a malicious local user or every possible filesystem race.

## Jobs and UI updates

The desktop tracks a pending exit or project switch separately from individual tab closes. The new project must have a readable main document before it can replace the old registry. Background file and target results carry a request number so stale responses can be ignored. Port discovery uses a blocking worker. Panel visibility is serialized alongside settings. The explorer cache refreshes on project open, file creation, agent completion and manual refresh.

The package dialog delegates to the Arduino backend and confirms changes to shared installations. The assistant confirms the destination and context before starting a request. Agent mode locks the editor during the run. External MCP sessions still have independent state and an independent permission model.

Long-running operations use `JobManager`, cancellation tokens, bounded output, and job status events. The GUI performs work on Tokio tasks and receives completion messages through a channel. Build output flows through a broadcast receiver filtered by job ID. Completed job history is trimmed on subsequent starts. Serial data is polled from bounded session queues and appended to capped strings. Plot history uses a `VecDeque`, so eviction at capacity is constant time.

The UI is not yet proven against the planned typing-latency, memory, startup, or 2 Mbaud throughput budgets.

## Serial ownership

PortArbiter releases a monitor before upload. A bound upload checks the USB vendor, product and serial against a fresh enumeration, and monitor resume checks the same identity. The desktop retries and can follow a uniquely identified board to a different port. Standalone agents receive monitor_error on a failed resume after a completed tool run. Serial sessions have one exclusive timed reader with packet remainder buffering.

## Integrated terminal

`kiln-terminal` is the only crate that touches a pseudo terminal. A session owns
the child process, the master side (for resizing), a writer behind a mutex, and a
reader thread that feeds a `vt100::Parser`. The UI never sees bytes: it reads a
screen snapshot under a short lock and writes keystrokes, so a flooding shell can
never block a frame. Two details are load-bearing:

- A Windows pseudo terminal opens with a cursor position query (`ESC[6n`) and the
  shell blocks until it is answered. `query::answer` replies to that, the device
  status report and the device attributes probe; without it the panel stays
  blank with a live process behind it.
- The parser is sized to the panel, and the pty is resized with it, so wrap
  points match what is drawn.

The app keeps one session per project, restarts it when the project changes, and
kills it on exit through `Drop`.

## Editor completion

`completion.rs` is a pure module: it turns a buffer and a caret into ranked
candidates from three sources (Arduino core API, control-flow snippets, and
identifiers already in the file) and applies an accepted candidate as a text
edit. It has no toolchain, no index build and
no background work, and is the fallback when no language server runs. The editor consumes Tab, Enter, Escape and the
arrow keys only while the popup is open, so ordinary typing is untouched.

## Language server

`language.rs` owns the connection to clangd. `kiln-build` produces `compile_commands.json` from
the Arduino CLI's compilation database or PlatformIO's project metadata, rewritten to name the
files people edit. A sketch gets `-x c++ -include Arduino.h`; errors about functions that the
sketch defines later are dropped, because Arduino declares them first. `--query-driver` names
exactly the compilers the build uses. Messages carry an epoch, so a restarted server cannot
answer for an old one. The server is restarted when the board changes or a build adds includes.

## Debugging

`debugger.rs` builds with debug information, then `kiln-debug` drives GDB. GDB connects either
to `kiln-sim` on a loopback port or to a server the user named. Programming a chip through a
debug server is a separate, explicit option. The simulator runs on its own thread at the speed
of the real chip; the window reads its pins through a shared `Board`.

## Plugins

A plugin is a function from text to text. `kiln-plugin` refuses modules with imports, limits
memory and instructions, and hashes manifest and module. `plugins.rs` runs only a digest that
the user allowed, on a blocking worker, and shows edits as a diff.

## Sessions and recovery

`session.rs` writes open files, caret, breakpoints, watches and unsaved text to the settings
folder every few seconds when they changed. Unsaved text returns only if the file on disk is
still the one it was based on; otherwise it is put aside and the user is told where.

## Updates

`updates.rs` does nothing until the user sets an address. It accepts HTTPS only, checks size
and SHA-256, and never runs what it downloaded.

## Intended next architectural steps

1. Move Arduino operations to a supervised, pinned `arduino-cli` gRPC daemon with vendored protos.
2. Put all UI-independent services behind the same command/event boundaries and add live IPC for MCP.
3. Add portable child-process supervision and cleanup.
4. Introduce performance benchmarks before optimizing the editor or serial rendering further.
