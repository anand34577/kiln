# Technical decisions

## Keep one native UI

Slint offers declarative component composition. Iced would express transitions through messages. Either would require replacing the existing custom editor layout, plotter integration, keyboard handling and window plumbing. Retaining egui and eframe preserves the current single-binary path and makes it possible to test real UI passes without a GPU. Manual control layout still needs keyboard, accessibility, scaling and large-document testing. No comparative performance benchmark was run.

## Own the window chrome

The window is undecorated and Kiln draws the title bar, the three window buttons and the resize borders. The alternative, keeping the native frame, cannot match a themed dark UI and leaves a system-coloured strip above a dark workbench. The cost is that everything the platform stops drawing has to be reimplemented and tested: dragging via `ViewportCommand::StartDrag`, buttons via `Minimized`/`Maximized`/`Close`, and pointer hit testing for eight resize directions. Windows snap layouts on the maximise button are not available without `WM_NCHITTEST`, and the window has no system shadow. These are accepted trade-offs, covered by headless command-level tests rather than screenshot comparison.

## Generated assets

The icon is produced by `tools/make-icon.py` (Pillow) rather than checked in as an opaque binary. It writes the raster sizes, the ICO, the RGBA blob used for the runtime window icon and an SVG of the mark, so the identity can be regenerated and reviewed as source. The Windows executable icon is attached by `crates/kiln-app/build.rs` through `embed-resource`; the build degrades to a warning when no resource compiler is present, and the path is written with forward slashes because the resource compiler treats backslash sequences in quoted strings as escapes.

## Project integrity

Use the existing tempfile dependency in production for unique sibling files and same-filesystem replacement. Write and sync the new contents before persistence. Keep settings backward-compatible through serde defaults. Never infer permission to discard edits from closing a window. Refuse collisions when creating files. Builds save dirty documents. Atomic replacement is per file and does not provide a transaction across multiple files or protect against every filesystem race.

## Hardware and providers

Keep package and build commands shell-free. Arduino CLI owns the indexes and dependency resolution. Use the configured executable, explicit confirmation and separate operation state. PlatformIO retains its opt-in download policy. Require an explicit destination for desktop uploads. A slow serial consumer receives an overrun error and must reopen the session. No data is sent to an AI provider on launch.

## Analyse source without a compiler

Pins, symbols and references come from a scanner over source text rather than from clangd.
It works before the first build, on code that does not compile, and for Arduino and
PlatformIO alike, at the price of precision: it does not evaluate `#if`, overloads or
runtime values. Where it cannot know, it says so instead of guessing. clangd adds
types, hover and exact definitions when it is installed, and never replaces this layer.

## One approval, one call

A dangerous tool pauses the agent run; the run is kept whole and resumes with the answer.
Approvals are not remembered, and Ask and Edit modes refuse writing tools in code rather
than by instruction. Providers are called over plain HTTP so that local and hosted
services share one path and no vendor kit is required.

## Simulate rather than require a probe

An Uno has no debug port that beginners can use. A small simulator makes breakpoints work on
the most common boards at once, and speaking GDB's protocol means real hardware uses the same
path. An existing simulator would have been a C library to build and ship.

## Plugins are text to text

Giving plugins files, network or processes would need permissions nobody can judge. A module
without imports cannot do harm beyond a bad suggestion, which a person reviews.

## Never run what was downloaded

The update check saves a verified file and stops there. Without signatures, starting it
automatically would trust the server with the whole computer.

## Dependencies

New since the insight work: `keyring` (system keychain), `similar` (diffs), `wasmi` (plugin
interpreter; pure Rust, no compiler), `semver`, `sha2` and `url`. All are MIT and/or Apache-2.0.
clangd, GDB and git are programs the user has; none is bundled.


`kiln-insight` adds `addr2line` 0.27 (crash addresses to lines), `object` 0.40 (firmware
symbols) and `cpp_demangle` 0.5 (readable C++ names). All three are MIT OR Apache-2.0 and
pure Rust.

The locked Windows Cargo metadata identifies egui and eframe 0.38.1 and tempfile 3.27.0 as MIT OR Apache-2.0, rmcp 3.16.0 as Apache-2.0 and serialport 4.10.1 as MPL-2.0. Inter and JetBrains Mono include OFL notices in assets/fonts. Apart from those three, no new third-party package was introduced. Full transitive license, vulnerability, trademark and packaging review remains open.
