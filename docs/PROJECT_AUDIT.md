# Kiln audit

Baseline on Windows, 43 passing tests across seven crates. No Git metadata or CI configuration was present. The existing native shell, project service, tool adapters, serial worker, agent and stdio server form a usable pre-alpha. See ARCHITECTURE.md for the boundaries.

## Priority and implementation order

1. Protect work. Project replacement and OS close bypass dirty tabs. Build saves clean files over outside changes. Predictable temp names can collide. New file fails for missing parents. Validate replacement projects before committing state.
2. Reduce UI load and stale state. Explorer recursively lists twice per frame. The status bar clones historical job logs. Board results lack request identity. Serial partial lines and history can grow indefinitely. Global shortcuts run behind modals.
3. Redesign launch and editing. Hide unavailable actions, give code the largest area, align line numbers with actual rendered text, synchronize theme consumers and expose errors locally.
4. Verify with native renders, regression tests, lint and a real AVR build. Document remaining risks separately.

## Remediation and verification

| Area | Change | Evidence |
| --- | --- | --- |
| Document integrity | Confirm switching or quitting, validate the next main file first, skip clean tabs, detect changes to dirty files, use unique sibling temporary files and exclusive nested creation | Dirty switch, missing main file, outside modification, UTF-8 edit and nested creation tests |
| Responsiveness | Move tree scans and port discovery to workers. Ignore superseded tree and board results. Limit undo, completed jobs, serial queues, log tails and per-frame serial reads | History, UTF-8 truncation and queue overrun tests. No latency benchmark |
| Native UI | Project launcher, simplified workbench, persistent panel visibility, shared palette, conditional commands and keyboard focus, measured line positions, literal find and replace all | Windows native screenshots and headless settings shortcut, Escape and Unicode tests |
| Builds | Stream desktop output, allow stopping a job, reset stale results, report nonzero CLI exit on failure and navigate absolute diagnostics inside the workspace | Uno compile and invalid sketch exercise. Windows path and parser tests |
| Packages | Board core and library listing, index refresh, search, install and removal via Arduino CLI with confirmation | Isolated AVR core setup plus an opt-in Servo index, search, install, list and remove test. Native installation button path and all package failure combinations still need interactive coverage |
| AI | Show endpoint and context before sending. Require a clean workspace before write-capable runs and suspend editor changes during them | Provider parsing and policy tests. No live provider or full agent-edit session |
| Window chrome | Frameless window with a custom title bar, window buttons, drag region, edge and corner resize, and a generated application icon embedded on Windows | Chrome regression tests (buttons, drag, resize zones, icon bytes) and native screenshots at 1280 x 800 and 980 x 700 |
| Automation | Windows, Ubuntu and macOS workflow for formatting, strict lint, tests, release build and CLI startup | Local checks on Windows. Hosted runners have not run |

## Interface overhaul, December 2026

The interface was redesigned and audited again. Defects found and fixed:

| Area | Defect | Evidence |
| --- | --- | --- |
| Window | Resize zones covered the close button and scrollbars; a maximised window could not be dragged; size was forgotten; a console window opened beside the app | Chrome and edge tests |
| Preferences | A damaged `settings.toml` stopped Kiln from starting; tool changes needed a restart; new sketches defaulted to the launch folder | Damaged preferences test |
| Editor | CRLF files were rewritten as LF; undo moved the caret and worked a letter at a time; Tab inserted a tab; Enter lost the indentation; `foo();//note` was not coloured as a comment; the whole file was coloured again on every frame | Unit tests and key-driven tests of the whole app |
| Completion | Accepting a call inserted its parameter names as code; `setup` could not expand; `Serial.` offered nothing; Enter after a finished word replaced it | Unit tests |
| Serial | Characters split across two reads became garbage; line ending was fixed; baud rate was forgotten; plot colours did not match the legend and the axis drifted | Decoder, settings and plot tests |
| Terminal | Blank cells collapsed so columns moved; scrolling and copy did not work; pasted newlines broke commands; Ctrl+C was lost | Terminal tests and a live shell |
| Builds | Stopping a build was reported as a failure; problems stayed hidden behind the output tab; the LED calculator rounded resistance down, past the rated current | Unit tests, rendered states |
| Lists | Long lists were measured with different spacing than they were drawn with | Rendered 200-board list |

## Insight and agent tools, December 2026

| Area | Change | Evidence |
| --- | --- | --- |
| Memory | Flash and RAM by symbol | Matches PlatformIO on a real Uno firmware: 4,710 and 649 bytes |
| Pins | Pin map and wiring conflicts for the selected board | Unit tests; found the `tone()`/PWM timer clash in a sample project |
| Build errors | Explanations in Problems, `compile` and `kiln explain` | Unit tests and the command line |
| Crashes | ESP reports recognised in serial output and decoded | Unit tests with recorded text. No real ESP crash, and no real ESP firmware, was used |
| Navigation | Search, outline, definition, uses, inline remarks that follow edits | Key-driven tests of the whole app |
| Files | Rename and delete with a dialog; never replaces, never leaves the project, protects the main file | Unit and whole-app tests |
| Serial | Hex, times, filter, save, reconnect; CSV from the plotter | Unit tests and renders. No device |
| Agent | Conversation, live steps, stop, one-call approvals; Anthropic tool use; write tools refused in Ask and Edit | Tests with scripted providers. No live provider |
| MCP | 29 tools, 4 prompts | A real stdio session |

## Debugger, language server, plugins and distribution, December 2026

| Area | Evidence | Not shown |
| --- | --- | --- |
| Simulator | Runs a real Arduino program; unit tests | Timing beyond instruction counts |
| Debugger | Kiln's own simulator from the window with no avr-gdb: a line breakpoint, a run to it, a line step, the marked line in the editor, pins, registers and the sketch's serial output, tested on a real compiled sketch; avr-gdb for a simulated board with variables and for a probe behind a GDB server | A real probe or board; no recorded end-to-end run of the avr-gdb paths |
| Instant verify | A fingerprint of the target, the settings and every project file with its size and time, plus the artifacts, kept per target in `.kiln/stamp.json`; unit tests for a changed sketch, a changed artifact, another target and a set of boards | A change to a library outside the project, which the Rebuild action covers |
| Language server | clangd 23 on an Arduino sketch from the window and on a PlatformIO project from the command line | Boards other than AVR |
| AI review, streaming, keychain | Tests with scripted providers | A live provider |
| Replace in files, Git | Tests on real folders and repositories | Very large repositories |
| Plugins | Hostile modules: imports, endless loop, memory, bad pointers | Modules from compilers |
| Updates | Local server: wrong checksum, wrong size, plain HTTP, existing file | A real release |
| Installer | Silent install, start and uninstall on Windows 11 for one user | Signing, other systems |
| Sessions | Crash, conflicting change, text given up on purpose | Power loss during a write |

## Remaining risks

- No USB board was used. Exercise upload failure and recovery, disconnects, changing ports, high throughput, plotter latency and bootloader resets with real devices. Serial open and close, native folder picking, project opening and disk persistence still include synchronous work.
- File replacement checks cannot prevent races after validation. A multi-file save can partially succeed. Explorer needs manual refresh for external changes. Unsaved text is kept unencrypted in the settings folder. File history is bounded by count, not bytes.
- The UI limits displayed output but the subprocess collector can retain large outputs. Cancellation kills the immediate process. Descendant cleanup, interrupted install recovery and timeouts require further work.
- Workspace writes and compile tools are enabled by default for a trusted MCP client. Do not connect untrusted clients or run unfamiliar projects. AI confirmation is once per project, provider and mode. The built-in agent asks before uploading, writing to serial or deleting, but not before editing a file. Its edits are listed afterwards to keep or undo. There is no general source redaction. Review the provider and workspace before sending.
- The inspector and editor still need keyboard-only, assistive technology, large-file, mixed-DPI and multi-monitor validation. Settings and visual themes have limited customization. The existing direct CLI architecture has no supervised daemon.
- The [feature roadmap](FEATURE_ROADMAP.md) tracks the remaining work. This milestone is pre-alpha.

## Windows release evidence

The optimized Windows binary passed board enumeration and compiled a disposable copy of Blink against Arduino AVR 1.8.8 for arduino:avr:uno. It reported 1,990 of 32,256 bytes flash and 200 of 2,048 bytes RAM. ELF, HEX and bootloader artifacts existed. A second fixture with invalid source returned exit code 1 and a line 1 diagnostic. The AVR setup used project-local Arduino directories. The shared CLI profile still has no cores installed.

The stdio client initialized, discovered 21 tools, read Blink.ino and received an approval error for an unauthorized upload request. No physical upload was attempted. The desktop was inspected at 125% display scaling on Windows. The final suite had 43 passing default tests and a separately passing isolated network test. Formatting, strict Clippy and the locked release build passed. The previous debug executable remained locked by an existing Windows session during the development build.

## 0.3.0 packaged verification, December 2026

Everything below was run on this Windows machine against the 0.3.0 sources and the exact
artifacts in `target/dist`. Nothing was published, and no board was attached.

| Gate | Result |
| --- | --- |
| `cargo fmt --all -- --check` | clean |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | clean |
| `cargo test --workspace --locked` | 221 passed, 11 ignored, 0 failed |
| `python -B -m unittest discover -s tools -p test_release.py` | 6 passed |
| `python -B -m unittest discover -s tools -p test_docs.py` | 11 passed |
| `python tools/docs.py --check` | no broken links, images or anchors in 12 pages |
| `actionlint ci.yml release.yml docs.yml` | clean |
| `cargo build --release --locked -p kiln-app` | finished cleanly (4m 11s on the first run, 33m 35s on the final rebuild) |
| `tools/package.ps1` | `kiln-0.3.0-windows-x86_64.zip` (about 115.1 MB) and `-setup.exe` (about 67.7 MB), with `SHA256SUMS-windows.txt` |

Packaged build, from a fresh extraction of that ZIP:

- `kiln.exe --version` reported `kiln 0.3.0`.
- `tools/check-starter.py` passed in 12.3 s: the packaged executable copied the kit into a
  temporary `KILN_STARTER_HOME`, compiled a sketch that includes Servo, Wire and ArduinoJson,
  and reported the AVR 1.8.8 core from its own private folder. No system Arduino CLI was used.
- A second launch against the same private folder took 1.8 s against 8.1 s for the first,
  which is the copy being reused rather than repeated.
- All seven starters (Blink, Heartbeat, AnalogPlot, Button, SerialControl, I2CScan,
  JsonSensor) compiled for `arduino:avr:uno` through the packaged executable.
- The kit upgrade path was exercised for real: after changing the kit's `manifest.json` and
  adding a file to its `data` folder, the next launch refreshed the bundled files and the
  manifest while a user-installed library under `user/libraries` survived.

Defects found and fixed in this revision:

| Area | Defect | Fix and evidence |
| --- | --- | --- |
| Firmware staleness | A build that never ran (missing tool, bad arguments) left the previous successful build recorded, so `debug_avr` and Tools could simulate and describe firmware that no longer matched the project | `ToolRegistry::forget_build` clears the build and the simulator on the error path, and the window does the same for its own builds. `a_build_that_never_ran_leaves_no_firmware_behind` |
| Starter kit | An existing installation could never take a newer kit, an interrupted copy was never repaired, and the copy ran with no window and no way to retry | `kiln_core::starter` keeps a `Setup` state, refreshes bundled files when the manifest differs, rebuilds a partial copy, reports progress and offers a retry. Four unit tests plus the packaged upgrade run above |
| Tool arguments | `verify_matrix` accepted numbers and empty strings as targets and reported them back as if they were boards | Targets are validated as non-empty strings before any build. `the_matrix_needs_named_targets_and_reports_each_one` |
| Documentation generator | The anchor checker compared against the `#` characters instead of the heading text, so a broken `page.md#anchor` link could never be caught | `tools/test_docs.py::test_a_missing_anchor_is_reported` fails without the fix |
| Release workflow | The Windows job selected its test binary with a wildcard over `target/package-test-*`, so an older extraction could be checked instead | Each job extracts the archive it just built into `target/check-<version>` and asserts `--version` before running `check-starter.py` |
| Release workflow | No way to rehearse packaging without a tag, and nothing stopped a manual run from publishing | `workflow_dispatch` added, `tools/release.py` falls back to the workspace version, `publish` runs only for tags |
| Documentation drift | `docs/mcp.md` described 29 tools, the README described the 0.2 release and claimed toolchains were not bundled, and `quick-start.md` told users to install Arduino CLI | Rewritten from the real tool list (37) and the packaged behaviour; `docs/DEVELOPING.md` and `docs/THIRD-PARTY.md` added; the site generator now fails on a broken link |

New automated coverage added: catalog availability with no toolchain, board options for both
project kinds, library search and examples without a toolchain, approved and denied
`install_package`, matrix argument validation and per-target results, the PlatformIO test
gate, firmware staleness, and the AVR simulator end to end (start, step, inspect, serial
input, A0, breakpoint, expected output, cycle limit, stop) against a hand-built AVR ELF, so no
compiler or board is needed.

Still not shown: no visible-window session was driven by hand for this revision, the Windows
installer was not installed and uninstalled here, no board was flashed, no probe was used, no
live model provider was called, the Linux and macOS archives were not run, and the workflows
were linted but not executed on hosted runners.
