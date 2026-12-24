# Changelog

What changed in each release, written for the person using the program rather than the person
who wrote it. The repository's [CHANGELOG.md](https://github.com/anand34577/kiln/blob/main/CHANGELOG.md)
has the same list with more detail.

## 0.9.0, December 2026

**A guide for the first upload.** Plug in the board and follow four steps. Kiln names a missing
driver, uploads the sketch and opens Serial at the right speed.

**A quicker, safer editor.** Use several carets, fold blocks and settle Git conflicts in the editor.
Large files respond faster. Kiln asks before one version of a file replaces another.

**Better answers when something is wrong.** Setup checks have a button that helps, and folders named
in any script build on Windows.

## 0.8.1, December 2026

**Build locks release reliably.** Finish a build and start another without a stale project lock, including when another process still holds a handle to the lock file. This fixes lock reacquisition on macOS.

## 0.8.0, December 2026

**A more comfortable workbench.** Scale the whole interface or change the editor font with the keyboard, install clangd with one click, and choose an AI provider's model at runtime. Git history now has a connected timeline, and long operations show progress.

**Devices reconnect without guesswork.** Port lists refresh automatically, remembered USB devices follow their identity across port changes, and connection notifications explain what happened. The optional second serial monitor is hidden until needed.

## 0.7.0, December 2026

**Review files before deploying.** Preview MicroPython modules, check syntax and verify the transferred files. Inspect a saved firmware release before restoring a supported Arduino or PlatformIO board. Use Devices to identify a board and Serial lab to check its responses. Agents can request the same file plan and device checks.

## 0.6.0, December 2026

**Exact board references and community plugins.** Choose the physical Uno R3, classic Nano or
ESP32-DevKitC V4 with WROOM-32E to see its headers, search pins and export an SVG. Discover
plugins from the starter catalog or an HTTPS JSON catalog; Kiln checks each download and asks
for permission to the exact version before it can run.

**A more useful everyday workbench.** Outline and Structure are clickable, files open quickly,
workbench and editor themes are independent, Libraries has its own rail, and Git and AI setup
are available from the workbench. Builds keep separate folders by board, with self-contained
starter toolchains for offline use.

## 0.5.0, December 2026

**Arduino ESP32 support.** Every selectable board in Arduino-ESP32 4.0.0, all 423 of them,
appears in Boards, with an **All ESP32** family beside the chip families and the exact model
with its menu options. Install the core from inside Kiln, with progress, Cancel and a retry.
The new **ESP32Info** starter prints the chip, revision, flash size and free heap every two
seconds at 115200 baud, so a board can prove itself without wiring anything.

**ESP32 sketches build on Windows again.** The core ran its prelink script through `cmd /c`,
which stopped at the first space in the path, so a data folder such as
`C:\Users\Ada Lovelace\ArduinoData` failed the build. Kiln now passes the property that keeps
the path in one piece.

## 0.4.0

Filter History by board and copy measurements into a spreadsheet. Search the user
guides for a task or try the simulator walkthrough on the home page.

## 0.3.0, December 2026

**Debugging without a debugger.** F5 used to need `avr-gdb` and a probe. It now runs the
compiled sketch on Kiln's own simulated Uno: put a breakpoint beside a line, press F5, and step
with F10. The editor marks the line the program is on, and the panel shows the pins, the
registers and what the sketch printed. `avr-gdb` still works and adds variables for those who
have it.

**Verify answers instantly when nothing changed.** After a successful build, Kiln remembers what
the build read. Pressing Verify again without an edit returns the last result instead of
compiling. **Rebuild** (Ctrl+Shift+R) compiles anyway, and is the way to pick up a library that
changed outside the project.

**A size history you can read.** History draws flash, RAM and build time over the last 30
builds, and lists which symbols grew or shrank in bytes. The build panel shows the change since
the last build of the same board beside each figure.

**A toolchain that repairs itself.** The bundled toolchain copies out on first run with a
progress row, can be retried, and repairs a copy that was interrupted. A newer kit refreshes the
bundled files in place and leaves your own libraries alone.

**Better errors.** A failed build is explained in plain words beside the compiler's message, and
`kiln doctor` checks the toolchain, the board support and the port, then prints a fix for each
problem.

## 0.2.0

Sketches and boards, the library browser, the serial monitor and plotter, the memory map, the
assistant with approvals, the MCP tools for other agents, sessions and crash recovery.

## 0.1.0

The first window: open a sketch, build it with the system Arduino CLI, upload it.

## How to see which version you have

**About** in the command palette (Ctrl+K) shows the version. From a terminal, `kiln --version`
prints the same thing.
