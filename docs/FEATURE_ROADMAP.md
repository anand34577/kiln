# Roadmap and verification limits

## Current state

Kiln edits, builds, uploads, debugs, monitors and version-controls Arduino and PlatformIO
projects in one native window, and offers the same tools to agents. It is still pre-alpha:
no physical board, debug probe or live AI provider has been used to test it.

## What a daily driver needs

Written from the point of view of someone who spends the whole day in it.

| Need | State |
| --- | --- |
| Nothing is ever lost: crash recovery, session restore | Done |
| Errors while typing, real completion, go to definition, formatting | Done, with clangd installed |
| See why the code misbehaves: breakpoints, variables, a board without a board | Done for AVR; other chips need a GDB server |
| Review every change the assistant makes, hunk by hunk | Done |
| Git without leaving: stage, commit, branch, compare, gutter marks | Done; merge conflicts still need the terminal |
| Line editing, matching brackets, go to line, replace in all files | Done; multiple cursors and folding are missing |
| Start from an example | Done for installed libraries |
| Know that a long build ended | Done, through the taskbar |
| Project reproducibility | Arduino profile pinning and PlatformIO environments. External libraries and unpinned platform versions can still drift. |
| Board options | Installed core menus and a physical header reference for Uno R3, classic Nano and ESP32-DevKitC V4 WROOM-32E |
| Two devices | Secondary monitor and USB identity matching. Validate re-enumeration on hardware. |
| Long serial sessions | Saved commands, trigger capture, automatic file rotation and ordered checks |
| Build history | Per-target history, size changes and budget checks |
| Tests | PlatformIO test actions, simulator debugging and hardware-independent starter checks |
| Recovery | Archived Arduino and selected PlatformIO releases, Pico BOOTSEL and optional signed manifests |
| Python | MicroPython file review, syntax checks, staging, digest confirmation and recovery on retry |
| ESP32 | Read-only partition inspection, crash context and selected recovery recipes. General partition editing remains open. |

## Recommended order

### 1. Prove it on hardware

- Upload, monitor and recover on real boards; wait for re-enumeration and match ports by
  VID, PID and serial number.
- Debug through OpenOCD or probe-rs with a real probe; publish which boards work.
- Try the assistant with live Anthropic and OpenAI-compatible endpoints.
- Run on Linux and macOS, with screen readers, and at mixed display scaling.

### 2. Reproducible projects

- Check profile reproducibility on a second workstation with a clean package cache.
- Expand the board-specific recovery matrix only after validating the vendor image layout.
- Extend size history with comparisons against pinned external tool versions.

### 3. Deeper editing

- Incremental highlighting and virtual rendering for very large files, multiple cursors,
  folding, rename through the language server, format on save.
- Live view of serial variables and plots next to the code.

### 4. Debugging

- Start OpenOCD and similar servers from Kiln instead of only connecting to them.
- Conditional breakpoints, memory and disassembly views, peripheral registers from SVD files.
- Simulator: PWM levels, more timers and USARTs, simple I2C and SPI devices.

### 5. Agents

- Let an external MCP client work in the open window instead of beside it.
- Saved conversations, token budgets, HTTP transport bound to localhost with a token.

### 6. Distribution

- Signing for Windows and macOS, a release server, signed update lists.
- Plugin events and panels, each with its own permission.

## Verification

See the [release notes](https://github.com/anand34577/kiln/releases) for shipped changes.
