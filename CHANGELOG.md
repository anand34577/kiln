# Changelog

All notable changes to Kiln are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses
[semantic versioning](https://semver.org/spec/v2.0.0.html).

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
