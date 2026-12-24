# Changelog

All notable changes to Kiln are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses
[semantic versioning](https://semver.org/spec/v2.0.0.html).

## [0.9.0] - 2026-12-24

### Added

- Guided first upload: connect, choose the board, upload and open Serial in one place. It names a
  missing Windows USB driver, recognises official Uno, Mega, Leonardo and Micro boards, and reads
  the serial speed from the sketch. Upload opens it when no port is selected.
- Several carets, code folding, and Keep mine, Keep theirs and Keep both for Git conflicts.
- Format on save and code ligatures, both off by default.
- A choice of versions when a file changed both in Kiln and outside it, with a copy as a way out.
- Buttons beside failed setup checks, and a check of the sketch name while it is typed.
- `kiln ports` works without a project. Reports, `kiln call` and `kiln mcp` accept `--fqbn` and
  `--environment`.

### Changed

- Typing and scrolling in large files is faster.
- The dashboard shows the relevant pages first, and starter sketches say what they need.
- The second serial monitor is hidden until it is asked for.
- Closing while a task runs offers to stop it, except while a board is being written.
- MQTT uses a small built-in client and the system's certificate check.

### Fixed

- Sketches in folders named in other scripts build on Windows.
- Line endings and older text encodings survive an edit. Unsaved text of a deleted file comes back.
- A damaged build history is kept aside instead of stopping new records.
- Every control has a name for screen readers, and low-contrast colors were corrected.

### Security

- Agent tools need `edit_build_config` to change files that decide what a build runs, and cannot
  write Git hooks or similar files at all.
- Provider keys are refused over plain HTTP outside the local network, and do not follow redirects
  to another server.
- A clangd download without a published checksum is refused.
- The MQTT library with known certificate flaws is gone, and CI scans for vulnerable dependencies.

## [0.8.1] - 2026-12-23

### Fixed

- Build locks are released explicitly when a build finishes, so a cloned or inherited file handle cannot keep the project locked. This fixes lock reacquisition on macOS.

## [0.8.0] - 2026-12-22

### Added

- One-click clangd setup: when the language server is missing, Install clangd on
  the start screen and in Preferences, under Tools, downloads the official
  binary from the clangd GitHub releases over https, checks it against the
  digest the release publishes, unpacks the one file it needs and points Kiln at
  it, with a progress bar while it downloads.
- Interface scale: Preferences, under Appearance, zooms the whole interface, and
  Ctrl+= zooms in, Ctrl+- zooms out and Ctrl+0 returns to 100 percent.
- Ctrl and the wheel over the editor, or Ctrl and Up/Down, change the code size,
  the way other editors do.
- Choose the AI model at runtime: the assistant asks a provider which models it offers
  (`/models`, OpenAI-compatible and Anthropic), keeps a chosen model per provider, and
  switches between them between questions. The providers dialog can load the model list
  for an address before saving it.
- Each assistant answer says which provider and model produced it, and the whole
  conversation can be copied as Markdown.
- Git history draws one connected timeline per commit with its branch tips, such as
  `HEAD -> main`.
- Builds show their running time beside the spinner in the header.
- Target device and monitor connections show brief, dismissible toast notifications. Physical
  removal, automatic reconnection and manual monitor changes use distinct wording, and the cards
  expose a polite accessibility status without taking focus.

### Changed

- Buttons, fields and segmented controls are taller in both densities, and icon
  buttons grow with them.
- The editor's first line sits lower, with room to breathe above the code.
- Segmented choices such as Memory's Flash and RAM highlight on hover, and the
  selected one shows in the accent colour.
- The Debug panel no longer draws a second copy of itself into the sidebar header, and
  asking for the sidebar in a window where it and the assistant do not both fit closes
  the assistant instead of leaving the sidebar hidden.
- Every button in the app is one of the shared styles: the dashboard's pages, the
  boards and libraries managers, the build history, the serial lab, wiring, MQTT,
  releases, second board and the utility calculators included. Sketch chips, the dock tab
  strip and the Tests panel follow the shared spacing scale.
- clangd is also looked for in the Arduino and PlatformIO tool folders, so PlatformIO's
  own clangd is found without setting a path. The Toolchains list explains what is
  missing without it.
- Library examples, git reads and model lists show a spinner while they load.
- Second board is now an opt-in "Second board (optional)" disclosure instead of permanent Serial
  clutter. Its purpose is explicit: an independent monitor for another physical board, not an
  upload target. An active second monitor remains visible.

### Fixed

- Serial port pickers refresh automatically while Kiln is running, including when a board is
  added, removed or assigned a different port. A remembered USB device follows its unique identity;
  a manually selected port is never treated as connected after it disappears.
- Removing a board closes stale primary and second-board monitor sessions instead of leaving a false
  connected state. The primary monitor waits and reconnects when its device returns, fatal serial
  writes close the worker, and every upload rescans ports without redirecting an approved flash to
  different hardware.
- Toast dismiss controls stay aligned for short and wrapped messages, and the Dashboard/Back to code
  action keeps its right margin.

## [0.7.0] - 2026-12-22

### Added

- Review and deploy MicroPython modules from Devices or MCP. Kiln checks syntax, verifies files on the board and keeps backups during replacement.
- Inspect firmware releases, restore supported Arduino and PlatformIO builds, and review original Pico UF2 transfers. Optionally require a trusted OpenSSH signature.
- Explore component examples, inspect ESP32 partitions and run ordered serial checks from the dashboard or an agent. Long recordings split into replayable files.

### Changed

- Upload approvals retain the reviewed target and device identity. Concurrent Kiln sessions coordinate access to serial ports.
- Agents can request a MicroPython plan before approval and see a shared diagnosis for failed builds and uploads.

## [0.6.0] - 2026-12-21

### Added

- Add clickable Outline and resizable Structure panes, quick file opening, and independent
  workbench and editor themes.
- Add a dedicated Libraries rail, board-aware library management, Git status and history, and
  configurable AI providers.
- Add exact physical board references for Uno R3, classic Nano and ESP32-DevKitC V4 with
  WROOM-32E, with pin search, details and SVG export.
- Discover community plugins from the pinned starter catalog or an HTTPS JSON catalog, with
  bounded downloads, digest-checked installation and per-version permission.
- Keep board-specific build folders separate and ship self-contained starter toolchains for
  offline Arduino and ESP32 builds.

## [0.5.0] - 2026-12-21

### Added

- Build for the ESP32 family on Windows, Linux and macOS. The catalog carries all 423 selectable
  definitions in Arduino-ESP32 4.0.0, an **All ESP32** family sits beside the chip families, and
  the board menu shows the exact model with its options.
- Install the ESP32 core from the app, with progress, Cancel and a retry when it fails.
- **ESP32Info** starter: reads the chip, revision, flash size and free heap and prints them every
  two seconds at 115200 baud, so a board can prove itself without wiring anything.
- Load and reset board options from the board panel.
- Debugging finds Xtensa and RISC-V GDB, and explains what an ESP32 needs for hardware debugging
  instead of offering `avr-gdb` arguments.
- Agents page `board_catalog` with `next_offset` and read each board's chip, and read
  `board_options` for the menu values.

### Fixed

- ESP32 sketches compile on Windows when the Arduino data folder or the project folder contains
  a space. The core ran its prelink script through `cmd /c`, which stopped at the first space,
  and Kiln now passes the property that keeps the path in one piece, on the normal and the
  pinned compile path alike.
- The pin map no longer gives a derivative ESP32 board the classic Dev Module's pins.

## [0.4.0] - 2026-12-20

### Added

- Choose a board or environment in History to compare its builds side by side in time.
- Copy timestamps, flash, RAM and build times into a spreadsheet without sharing project paths or symbol names.
- New Git projects with no ignore file exclude common secret headers, device recordings, logs and environment files by default.
- Follow a visual tour and search the same user guides on Pages and the Wiki.

### Fixed

- The AVR simulator gives each Continue a fresh cycle budget, so delayed breakpoints can be reached.
- Interrupted history writes no longer block later builds from recording measurements.
- The Git panel test now waits for short asynchronous updates on Windows.

## [0.3.0] - 2026-12-20

### Added

- Debugging with F5 no longer needs an external debugger. The default is Kiln's
  own AVR simulator: click beside a line number (F9) for a breakpoint, F5 to run
  to it, F10 to step to the next source line, F11 and Shift+F11 to step in and
  out. The editor marks the stopped line, and the panel shows pins, registers and
  the serial output the sketch prints. Breakpoints are kept with the session.
- `avr-gdb` is still used when it is installed: a simulated board through GDB
  adds variables and watch expressions, and a GDB server such as OpenOCD reaches
  a real probe.
- Verify answers from the last build when nothing has changed. A fingerprint of
  the target, the build settings and every project file with its size and time,
  plus the artifacts, is kept per target in `.kiln/stamp.json`.
- Rebuild (Ctrl+Shift+R, or the button in Firmware) compiles anyway and clears
  the record, which is also how a library changed outside the project is picked
  up.
- Restarting the debugger on unchanged sources skips the debug build, keeping its
  own record in `.kiln/debug-stamp.json`.
- History draws flash, RAM and build time over the last 30 builds, with a reading
  under the pointer, and still lists which symbols grew or shrank in bytes.
- The build panel shows how much flash and RAM a build cost since the last build
  of the same target.
- The bundled toolchain is copied out of the installer on first run with a
  progress row, a retry, and repair of a copy that was interrupted.
- A kit with a newer manifest refreshes the bundled files in place and leaves
  libraries the user installed beside them alone.
- `kiln doctor` reports what a build and upload need, with a fix for each problem
  it finds.

### Changed

- Builds and uploads wait while the bundled toolchain is still being prepared,
  and say so instead of failing deep inside a compiler run.
- `verify_matrix` rejects numbers and empty strings as targets.
- Documentation is generated from the repository, with its links and anchors
  checked by a test.

### Fixed

- A build that never ran (missing tool, bad arguments) left the previous
  successful build recorded, so Tools and the simulator could describe firmware
  that no longer matched the project. The record is now cleared on every failure
  path.
- The documentation link checker could not fail on a broken `#anchor`.
- The release workflow picked its test binary with a wildcard, had no rehearsal,
  and a manual run could publish. It now extracts the exact versioned file,
  supports `workflow_dispatch` as a rehearsal, and publishes only for tags.

## [0.2.0]

Sketches, boards, libraries, serial monitor and plotter, memory maps, the
assistant, MCP tools, sessions and crash recovery.

## [0.1.0]

First working window: open a sketch, build it with the system Arduino CLI, upload
to a board.

[0.3.0]: https://github.com/anand34577/kiln/releases/tag/v0.3.0
