# Building and uploading

Three actions compile or write a sketch, and they are easy to confuse.

| Action | Shortcut | What it does |
| --- | --- | --- |
| **Verify** | Ctrl+R | Compiles. Answers from the last build if nothing changed. |
| **Rebuild** | Ctrl+Shift+R | Compiles again from scratch, even though nothing changed. |
| **Upload** | Ctrl+U | Compiles, then writes the program to the board on the selected port. |

## Verify answers instantly when nothing changed

After a successful build, Kiln records what the build read: the board, the build settings, and
every file in the project with its size and modification time. It also records the artifacts
it produced.

Press **Verify** again without editing anything, and it answers from that record instead of
running the compiler. The status bar says *Up to date* and the Output tab explains that
nothing was compiled. On a large project this is the difference between a couple of seconds
and a fraction of one.

What that record cannot see is a library or a core that changed **outside** the project folder.
That is what **Rebuild** is for: it ignores the record and compiles, and it is also the fastest
way to rule the cache out when a build behaves oddly.

The record is kept per board, so a set of boards checked one after another is not rebuilt for
each other. It lives in `.kiln/stamp.json` inside the project, and deleting it is safe.

## Reading the output

The **Output** tab is the compiler's own words, unedited, with the ends trimmed. The last few
lines are the ones that matter:

```
Sketch uses 2314 bytes (7%) of program storage space.
Maximum is 32256 bytes.
Global variables use 214 bytes (10%) of dynamic memory,
leaving 1834 bytes for local variables. Maximum is 2048 bytes.
```

If the build failed, those lines are replaced by the error. **Problems** is the same failure
with the noise removed: one row per error, the file and line, the message, and a sentence
explaining what it means and how to fix it. Clicking a row jumps to that line in the editor.

`warning` lines are worth reading once. A sketch that builds with a warning about an
uninitialised variable usually misbehaves later.

## The size figures

The build panel shows flash and RAM after each successful build, against the limit for the
board:

- **Flash** is the program itself. When it fills up, the sketch no longer fits and the linker
  says so.
- **RAM** is the global variables that exist before `setup()` runs. This one is more dangerous:
  a sketch that uses 80% of RAM at compile time can still fall over at run time, because
  `String` concatenation and deep call stacks need the rest.

The number beside each figure is the change since the last build of the same board, so a
change that costs 400 bytes is visible immediately, before it costs 4000. **Memory** shows
where those bytes went, and **History** shows the trend over the last 30 builds. See
[Memory, serial and the plotter](Memory-Serial-and-Plot).

## Uploading

1. Plug the board in and wait for the port to appear in the header.
2. Check the board in the header is the one in your hand.
3. Press **Upload**.

The build happens first, then the board is reset and written. Kiln closes the serial monitor
on that port for the duration and reopens it afterwards, because two programs cannot hold the
same port.

When the upload finishes, the board restarts on its own. If it seems dead, press its reset
button; some boards need that.

### The two upload failures worth knowing

- **Port busy**: another program holds the port, often a serial monitor you left open, or a
  second copy of Kiln. Close it and press Upload again.
- **Board not in sync** or **stk500_recv(): programmer is not responding** on a clone Nano:
  the bootloader is the old one. Open **Boards**, choose **Load board options**, and pick
  **ATmega328P (Old Bootloader)**.

## Building without the window

The same builds run from a terminal, which is useful in a script:

```bash
kiln doctor --project path/to/project     # can this project build here?
kiln build --project path/to/project      # compile only
```

`kiln doctor` exits with code 1 when the project cannot build, and prints the reason and the
fix, so it works as a pre-flight check in automation.

## What is not tested

Uploading has been exercised on Windows with a real Uno. The Linux and macOS packages build in
CI but have not been run on those systems, and hardware debugging through a probe is untested
in this release. If you hit one of those paths, an issue with the Output tab contents is
genuinely useful.
