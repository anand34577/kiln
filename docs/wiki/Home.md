# Kiln

Kiln is a desktop program for Arduino and PlatformIO projects. It builds the sketch, uploads
it to a board, shows what the program costs in flash and RAM, draws the serial port, and can
step through the program on a simulated board when you have no hardware on the desk.

It runs on Windows 10 and 11, Linux and macOS.

## If you have five minutes

1. Install Kiln from [Releases](https://github.com/anand34577/kiln/releases) and start it.
2. On the start screen, choose **Try Blink**. A working sketch opens.
3. Press **Verify** in the header. The Output tab shows the compiler and ends with the size
   of the program.
4. Open **Memory** in the bottom dock. The treemap shows what the sketch uses.

That path needs no board, no cable, no terminal and, on Windows, no network.

## What each part of the window is

- **The left rail** switches the side panel: Explorer, Search, Outline, Source control,
  Debug, Boards, Pins and Tools.
- **The middle** is the editor. The gutter on its left holds breakpoints.
- **The header** has the board, the port, and the two actions that matter most: **Verify**
  and **Upload**.
- **The bottom dock** has Output, Problems, Serial, Plotter, Memory, Terminal, Tests and
  History.
- **Ctrl+K** opens the command palette, which reaches everything else by name.

## Where to go next

- [Getting started](Getting-Started): install, first run, first sketch, first upload.
- [Boards and cores](Boards-and-Cores): pick a board, install support for one, pin versions.
- [Libraries](Libraries): the library browser, examples, and what ships offline.
- [Building and uploading](Building-and-Uploading): verify, rebuild, upload, and what the
  output means.
- [Debugging](Debugging): breakpoints, stepping, and the simulator.
- [Memory, serial and the plotter](Memory-Serial-and-Plot): what fills the chip and what the
  board is saying.
- [Troubleshooting](Troubleshooting): the messages you are most likely to meet, and the fix
  for each.
- [Changelog](Changelog): what changed in each release.

## If you want to work on Kiln itself

Read [CONTRIBUTING.md](https://github.com/anand34577/kiln/blob/main/CONTRIBUTING.md) in the
repository. It covers the toolchain, the commands CI runs, the crate layout and the style.
