# Changelog

What changed in each release, written for the person using the program rather than the person
who wrote it. The repository's [CHANGELOG.md](https://github.com/anand34577/kiln/blob/main/CHANGELOG.md)
has the same list with more detail.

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
