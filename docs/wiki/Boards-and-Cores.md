# Boards and cores

A *board* is the physical chip in front of you. A *core* is the software that knows how to
compile for it. Kiln keeps the two separate, because most "it will not compile" problems are
a board with no core installed behind it.

For ESP32 projects, see [ESP32 setup and chip selection](ESP32).

## Choosing a board

1. Open **Boards** in the left rail.
2. Type in the search box, or scroll. Installed boards come first.
3. Click a board to select it. The header shows it from then on, and the choice is remembered
   for that project.

The board's name in the header is the short name. The full identifier, called an FQBN, is
what the compiler actually uses (`arduino:avr:uno` for a Uno).

## What is ready offline

The packaged AVR core and compiler support offline builds with these boards and libraries.

- Arduino Uno R3, classic Nano, Mega, Leonardo, Micro, Pro Mini, and the rest of the AVR
  family the core lists
- The libraries listed in [Libraries](Libraries)

The Nano Every needs the separate megaAVR core. Other families, including ESP32, ESP8266, RP2040 and the SAMD/SAM boards, show **needs download** until their cores are installed.

## Installing support for another board

1. Open **Boards**, find the board, and click it.
2. If it says **needs download**, choose **Install support**.
3. Kiln asks the Arduino CLI to install that platform. The download is a few tens to a few
   hundred megabytes depending on the family, so this is the one step that needs a network
   connection.
4. The row changes to installed when it finishes, and the board becomes selectable.

If the install fails, the Output tab has the CLI's own message. A failed install can be
started again; nothing is left half-installed inside your project.

## Board options

Some boards are really several boards. A Nano can have an old or a new bootloader; an ESP32
has a flash size and a partition scheme. Kiln reads these menus from the installed board core.

1. Select the board.
2. Open **Board → Board options…**.
3. Pick the variant that matches the hardware in your hand. The menu on the Nano that matters
   most is the processor: **ATmega328P** for the classic Nano, **ATmega328P (Old Bootloader)**
   for the clones that fail to upload otherwise.

The choice belongs to the selected board and is applied to every build until you change it.

## Board reference

Open **Board reference…** from **Boards**, **Pins**, or the command palette. Choose the exact
physical board: **Arduino Uno R3**, **Arduino Nano (classic)**, or **ESP32-DevKitC V4 with
WROOM-32E**. The component-side diagram shows header positions and USB orientation. Search
highlights matching pins without moving them, and clicking a pin shows its identifier and
functions.

**Save SVG…** exports the same diagram with the manufacturer link and board revision attached.
The reference never changes the build target. A generic ESP32 target does not identify a physical
header layout, so select the exact reference before wiring. GPIO16 and GPIO17 availability depends
on the module; verify the WROOM-32E marking.

## Pinning versions

A build that works today should work next year, on another machine. **Build & pin versions**
writes a `sketch.yaml` beside the sketch naming the core version, the board options and the
library versions the build used.

With that file in place, a second machine builds the same thing, and Kiln offers to install
whatever is missing rather than silently using a different version. Commit `sketch.yaml` with
the project if you keep it in source control.

## PlatformIO projects

Opening a folder with a `platformio.ini` in it switches Kiln to the PlatformIO backend for
that project. The environments in the file become the targets you can choose, and builds run
through `pio` instead of the Arduino CLI.

PlatformIO may want to download packages on its first build. Kiln treats that as a decision
for you: `platformio_allow_package_installs` in `settings.toml` says whether a build is
allowed to reach the network. When it is off and a package is missing, the build says so
instead of downloading it.

## Pins

**Pins** scans the project for pin assignments and possible conflicts before you build.
Check the board pinout and library documentation before wiring. Dynamic assignments and
pins used inside dependencies can escape a static scan.
