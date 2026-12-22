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

Check the Actions run for the exact commit before relying on a test result.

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

## Hardware-free workbench checks

Use a system Arduino CLI with the matching AVR and ESP32 cores, Python 3, PlatformIO and an OpenSSH version supporting `ssh-keygen -Y`. The commands below use Windows paths. Adjust the binary path on other systems.

```powershell
cargo build --locked -p kiln-app
python -m unittest discover -s tools -p 'test_*.py'
python tools/check-mcp.py target/debug/kiln.exe
python tools/check-workbench.py target/debug/kiln.exe
python tools/check-python-plan.py target/debug/kiln.exe
python tools/check-recovery.py target/debug/kiln.exe --build
```

The recovery check builds only the checked-in C3 and BlackPill fixtures in temporary directories. PlatformIO can install packages. The check signs test manifests using a disposable key and tests missing signatures, changed manifests and changed firmware. It never runs an upload target. To reuse existing builds instead, set `KILN_C3_PROJECT` and `KILN_STM_PROJECT` to absolute paths of matching compiled fixtures and omit `--build`. The fixtures are in `crates/kiln-build/tests/fixtures`.

Set both project variables before running `cargo test --workspace --locked -- --ignored vendor_recipes_preserve_checked_binary_images signed_manifest_binds_bytes_and_identity`. The vendor test inspects PlatformIO's no-build environment and verifies that staging preserves all images. The signing test uses a fresh local key. Additional device-free checks are available through `tools/check-mpremote.py` in a Python environment with mpremote 1.29.0. The fake transport runs the packaged helper against a temporary directory.

For manual testing, record the board revision, core version, port identity, firmware digest and backup location. Confirm the correct board before writing. Keep production keys, serial transcripts and local handoff notes out of packages. The packaging scripts copy only files listed in `tools/package_docs.py`.

## Device acceptance record

Keep one record per physical board and host combination. Record the application version, source revision, OS, board and module revision, vendor platform version, connection type, bootloader mode, profile name, expected firmware digest, backup location and result for each step. Redact serial numbers and credentials from shared records.

| Trial | Expected result | Evidence to retain |
| --- | --- | --- |
| Deny an assistant upload | The device and monitor remain unchanged | Approval outcome and monitor transcript |
| Change a reviewed module or firmware image | The backend refuses the old review digest | Error message and both digests |
| Hold the port in another Kiln session | A second session reports contention without taking over | Session names and error |
| Disconnect before upload starts | No other board receives the upload | Device inventory before and after |
| Reconnect the same device on a new port | A remembered unique identity follows the correct board | Redacted inventory and resumed output |
| Connect two indistinguishable devices | No ambiguous automatic recovery | Disabled controls or refusal |
| Upload a disposable Blink build and restore a known release | Expected program output returns after each reset | Vendor output, boot log and ordered serial check |
| Deploy a Python package to a backed-up board | Nested imports resolve and the reviewed plan receipt matches | File inventory, interpreter version and output |
| Retry an interrupted Python copy on a disposable filesystem | Pending replacements roll back before staging resumes | Previous and resulting file hashes |
| Verify original Pico BOOTSEL | Only a manually selected, compatible volume accepts a new file | Target, digest and reboot output |

Start with Uno and classic Nano. Continue with ESP32, C3 and S3 using their documented interfaces. Use a dedicated serial adapter for the supported BlackPill fixture. Never interrupt a firmware flash to simulate a file-copy failure. Run power loss experiments only on disposable media and with a recovery procedure available. Separate vendor transfer success, device readback and application startup in the results.

For the assistant, direct a provider selected by the operator to a disposable project. Review the context before sending. Confirm refusal, cancellation, changed-file approval and retry behavior. Keep credentials in the platform keychain. For distribution, test each native package under a clean account, confirm the displayed version and validate checksums before any publication.
