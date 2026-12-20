# Libraries

A library is code someone else wrote that your sketch includes: `#include <Servo.h>`. Kiln
lists what you have installed, what the package index offers, and which of them ship with the
app so they work offline.

## What ships offline

These are installed in the bundled toolchain and work with no network on Windows:

- **Servo**, **Stepper**, **LiquidCrystal**, **SD**, **ArduinoJson**, **ArduinoMqttClient**
- The AVR core's own **Wire**, **SPI**, **EEPROM**, **SoftwareSerial** and **HID**

Everything else needs the package index, which needs a network connection the first time.

## Installing a library

1. Choose **Packages** (from **Tools** in the left rail, or the command palette with Ctrl+K).
2. Type the name. Results show installed libraries first, then what the index offers.
3. Choose **Install** on the one you want. The version that gets installed is the latest one
   the index lists for your board.
4. The library appears in the installed list, with its version, and `#include` for it now
   compiles.

Removing a library is the same screen: pick the installed one, choose **Remove**. Your sketch
is not touched, so a sketch that needed it will fail to compile afterwards, and say so.

## Version pinning

Two copies of the same library with different versions are a common source of "it compiles on
my machine". **Build & pin versions** in **Boards** records the exact library versions in
`sketch.yaml`, next to the core version and the board options. See
[Boards and cores](Boards-and-Cores#pinning-versions).

If a project has a `sketch.yaml` naming a version you do not have, the build reports the
mismatch rather than quietly using a different one. That is a deliberate choice: a build that
does not match the pinned versions is not the build you meant to test.

## Examples

Most libraries arrive with examples, and reading a working example is faster than reading
documentation.

1. On the start screen, choose **Library examples…**.
2. Pick a library, then an example. The list shows what each one demonstrates.
3. Opening one writes a copy into your sketchbook. Your copy is editable; the original in the
   toolchain is not touched.

Examples are the fastest way to check that a newly installed library works at all: open its
simplest example, press **Verify**, and if that compiles, the library is fine and the problem
is in your sketch.

## A library that is not in the index

Some libraries live only in a zip or a git repository. Put the folder where the Arduino CLI
looks for user libraries, which is the `libraries` folder inside your user data folder, then
restart Kiln so it is picked up. **Preferences > Tools** shows where the CLI was found, which
is the folder that holds `libraries`.

For PlatformIO projects, dependencies belong in `platformio.ini` under `lib_deps` and are
installed by `pio` when a build is allowed to reach the network.

## When a library is missing

The compiler says something like `fatal error: Servo.h: No such file or directory`. Kiln's
Problems tab explains it in plain words and names the library that usually provides that
header. If it is one of the bundled ones, the toolchain copy may be incomplete: **Toolchains**
has **Retry setup**, which repairs a copy that was interrupted.
