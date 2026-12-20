# Developing Kiln

This guide is for people building Kiln from source or changing it. For installing and using
a release, start with [the README](../README.md) and [the quick start](quick-start.md).

## Requirements

- Rust 1.95 or newer. Development used Rust 1.99.0.
- A C toolchain for the `wgpu`/`egui` stack (MSVC on Windows, `build-essential` plus
  `libfontconfig`/`libxkbcommon` on Linux).
- Optional, for working on the parts that call real tools:
  - [Arduino CLI](https://arduino.github.io/arduino-cli/) on `PATH` (1.5.1 was used) with the
    cores you test.
  - Python and [PlatformIO Core](https://platformio.org/install/cli) with `pio` on `PATH`
    (6.2.0 was used).
  - `clangd` for the language-server path, `avr-gdb` (from PlatformIO's AVR toolchain) for
    hardware-style debugging.

The bundled offline toolchain is described in [the third-party inventory](THIRD-PARTY.md).

## Build and run

```bash
cargo build -p kiln-app
cargo run -p kiln-app -- --project examples/Blink
```

On Windows the binary is `target\debug\kiln.exe`. `examples/PlatformIOBlink` is the
PlatformIO sample. For an optimized build:

```bash
cargo build --release --locked -p kiln-app
```

Without a project argument Kiln opens the launcher.

## Layout

| Crate | Responsibility |
| --- | --- |
| `kiln-core` | Settings, events, jobs, and the private copy of the bundled toolchain |
| `kiln-project` | Project model, file tree, rope-backed documents, the edit service |
| `kiln-build` | Arduino and PlatformIO backends, the board catalog, diagnostics, packages |
| `kiln-insight` | Pins, memory, build-error explanations, ESP crash decoding, symbol search |
| `kiln-debug` | GDB/MI client used by the debugger |
| `kiln-sim` | AVR simulator (ATmega328P, ATmega2560) with a GDB server stub |
| `kiln-serial` | Serial ports, the port arbiter, plot parsing |
| `kiln-lsp` | clangd setup from the real compile database |
| `kiln-terminal` | Pseudo-terminal shell |
| `kiln-git` | Repository state for the source-control panel |
| `kiln-plugin` | Sandboxed WebAssembly commands |
| `kiln-agent` | Provider clients, tool calling, the agent loop |
| `kiln-mcp` | The tool registry shared by MCP and the built-in agent |
| `kiln-app` | The `egui`/`eframe` window, panels, dialogs and the CLI |

`docs/ARCHITECTURE.md` covers the data flow between them, and
`docs/TECHNICAL_DECISIONS.md` records why the risky choices were made.

## Verification

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
python -B -m unittest discover -s tools -p test_release.py -v
python -B -m unittest discover -s tools -p test_docs.py -v
python -B tools/docs.py --check
target/actionlint.exe .github/workflows/*.yml
```

`docs/PROJECT_AUDIT.md` records what each gate covered on the last revision.

Some tests need real tools and networks and are ignored by default:

| Test | Needs |
| --- | --- |
| `cargo test -p kiln-build isolated_servo_round_trip -- --ignored` | Network; uses temporary Arduino directories |
| `KILN_CLANGD` set, then the `kiln-lsp` tests | A clangd binary |
| The debugger tests | Arduino CLI with the AVR core and `avr-gdb` |
| `cargo test -p kiln-app example_passes_in_simulator -- --ignored` | Unity firmware built into `examples/PlatformIOBlink/.pio/kiln-tests` |

Every screen can be rendered without a window, which is how the UI is checked on a machine
with no display:

```powershell
$env:KILN_GALLERY = "$PWD\target\gallery"; cargo test -p kiln-app gallery -- --ignored
```

## The bundled toolchain

`kiln_core::starter` copies the kit beside the executable into a private folder the first
time the app runs, so a packaged build needs no system Arduino CLI and no network.

- The kit lives next to `kiln.exe` as `starter/` and is identified by its `manifest.json`.
- The copy goes to the platform data folder (`%LOCALAPPDATA%\kiln\kiln\arduino-v1` on
  Windows). `KILN_STARTER_HOME` overrides the parent folder, which is how the packaged build
  is tested without touching a real installation.
- A newer `manifest.json` refreshes the bundled files in place and keeps anything the user
  installed; a copy that stopped halfway is made again; an interrupted temporary folder is
  discarded.
- The window opens first and shows progress; the CLI paths, the board list and the agent move
  onto the kit as soon as it is ready, and builds wait until then.
- `kiln_core::starter::adopt` re-points a tool path that names the system CLI or a stale
  `starter/` path, so a moved portable folder repairs itself.

`tools/starter.py` builds the kit for the current platform. It refuses to overwrite an
existing `target/starter`; delete it deliberately if you want a fresh one.

```bash
python tools/starter.py
python tools/check-starter.py target/release/kiln.exe   # offline compile through the app
```

## Packaging

```powershell
./tools/package.ps1                     # ZIP + installer (needs Inno Setup 6)
./tools/package.ps1 -NoInstaller        # ZIP only
./tools/test-package.ps1                # hashes, extraction, version, contents
./tools/test-package.ps1 -TestInstaller # also install and uninstall, in a clean account
```

`tools/package.sh` produces the Linux and macOS archives. Neither script publishes anything;
that is the tag-triggered workflow described in [releasing](releasing.md).

## Release checks that need a human

These are not automated yet, and they are the ones most likely to break a release:

- A first run in a clean account with networking disabled.
- One sketch compiled and uploaded on real hardware.
- The Windows installer installed and uninstalled over an existing installation.
- The Linux and macOS archives extracted and run on their own platforms.
