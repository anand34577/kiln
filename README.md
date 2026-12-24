<p align="center">
  <img src="assets/banner.png" alt="Kiln: build, inspect and debug Arduino sketches without leaving the desktop" width="100%">
</p>

<p align="center">
  <a href="https://github.com/anand34577/kiln/actions/workflows/ci.yml"><img src="https://github.com/anand34577/kiln/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <img src="https://img.shields.io/badge/licence-GPL--3.0-blue" alt="Licence: GPL-3.0">
  <img src="https://img.shields.io/badge/version-0.9.0-informational" alt="Version 0.9.0">
  <img src="https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20macOS-lightgrey" alt="Windows, Linux and macOS">
</p>

**[Download Kiln](https://github.com/anand34577/kiln/releases/latest)** · [User guide](https://anand34577.github.io/kiln/) · [Wiki](https://github.com/anand34577/kiln/wiki) · [Troubleshooting](docs/wiki/Troubleshooting.md)

# Build your first Arduino sketch without a board

Kiln is a desktop IDE for Arduino, PlatformIO and MicroPython. Open **Try Blink**, choose **Tests**,
enter `led:1` under **Expected serial text** and select **Build & simulate**.
The bundled compiler builds your sketch and the Uno simulator checks what it prints.
You can try this offline, before you plug in a USB cable.

![Kiln tour showing compiler output, the flash treemap and serial readings](assets/screenshots/workbench.gif)

| When you want to… | Open |
| --- | --- |
| Find out why your firmware grew | **History** to compare builds for one board, then **Memory** to find large functions |
| Check a sensor reading | **Serial** for raw messages or **Plotter** to follow values over time |
| Reproduce a build on another computer | **Boards** to pin your Arduino core and libraries |
| Learn from a working project | **Library examples** to edit a copy while keeping the original intact |
| Review a proposed fix | **Assistant** to inspect the changes before applying them |

## Features

- **Build offline.** The Windows package carries Arduino CLI, the AVR core and the compiler,
  so an Uno sketch builds with the network unplugged. The first launch copies that toolchain
  into your user folder, with a progress row, and every launch after it reuses the copy.
- **Verify instantly.** An unchanged project answers from the last build, and Rebuild
  compiles anyway.
- **See what fills the chip.** A treemap of flash and RAM by symbol, your code in one colour
  and the core in another, with a list of what grew or shrank since the previous build.
- **Debug without a probe.** F5 runs the compiled sketch on a simulated Uno: line
  breakpoints, a line-by-line step, live pins, registers and the serial output the sketch
  prints. `avr-gdb` and a real probe are optional, not required.
- **Plot the serial port.** `name:value` pairs or bare numbers, with a monitor that survives
  a board being unplugged.
- **Check the wiring.** Pins in use, conflicts, and what each one drives.
- **Ask an assistant, with approvals.** Read-only answers, proposed diffs you accept hunk by
  hunk, and a tool layer that always pauses before uploading, deleting or installing.
- **Script it.** The same analysis runs from the command line with `--json`, and the same
  tools are served over MCP.

## Download and install

Take the files from [Releases](https://github.com/anand34577/kiln/releases).

| Platform | File |
| --- | --- |
| Windows 10/11, 64-bit | `kiln-0.9.0-windows-x86_64-setup.exe` (installer) or `kiln-0.9.0-windows-x86_64.zip` (portable) |
| Linux x86-64 | `kiln-0.9.0-linux-x86_64.tar.gz` |
| macOS (Apple silicon) | `kiln-0.9.0-macos-aarch64.tar.gz` |

The installer needs no administrator rights and can add a desktop shortcut and a `PATH`
entry; both are optional. Uninstalling keeps your settings and projects. The portable ZIP
runs from any writable folder, including a USB stick, and can be moved later.

The builds are not signed yet, so Windows SmartScreen and macOS Gatekeeper will warn the
first time. Compare the download against `SHA256SUMS-windows.txt` in the release if you want
to be sure it arrived intact. Windows is the platform tested by hand; the Linux and macOS
archives are built and self-checked by the release workflow with no manual GUI testing recorded.

Disk space: the Windows package unpacks to about 405 MB, of which 372 MB is the bundled
toolchain. On first launch Kiln copies that toolchain into your user data folder, needing
about 340 MB more, so allow roughly 800 MB free. Later launches reuse the copy.

## Quick start

1. Start Kiln. The first launch copies the bundled toolchain into your user data folder and
   shows a progress bar. It happens once and takes a few seconds.
2. Choose **Try Blink**. Kiln makes an editable copy of a working sketch.
3. The board is already an **Arduino Uno**. To see the code do something without hardware,
   open **Tests** in the bottom dock, type `led:1` in **Expected serial text**, and choose
   **Build & simulate**. Kiln compiles the sketch and runs it on a simulated Uno; `led:1`
   appears in the result when the sketch printed what you expected.
4. **Verify** compiles for real hardware. **Upload** writes to a board once you pick its port.

Building from source is four commands; see [CONTRIBUTING.md](CONTRIBUTING.md):

```bash
cargo build -p kiln-app
cargo run -p kiln-app -- --help
```

## Choosing a board

Open **Boards** in the left rail. Kiln lists boards it knows about, installed ones first.

- Uno, Nano, Mega and the rest of the AVR family are ready to build offline.
- Nano and some others have options such as the processor. Open **Board → Board options…**.
- ESP32, ESP8266, RP2040 and the SAMD/SAM boards show as **needs download**. Choose
  **Install support** and Kiln fetches the core with the Arduino CLI; that first install
  needs a network connection.

Open **Board reference…** for exact Uno R3, classic Nano and ESP32-DevKitC V4 header diagrams,
pin search and SVG export. It is independent of the selected build target; see
[Boards and cores](docs/wiki/Boards-and-Cores.md#board-reference).

**Build & pin versions** writes a `sketch.yaml` naming the core, board options and library
versions, so a second machine builds the same thing.

## Libraries and examples

Open **Libraries** in the left rail to search the Arduino registry, see installed versions, and install
a library by name. On the start screen, **Library examples…** lists the examples that came
with your installed libraries, and opening one creates your own copy.

Bundled offline: Servo, Stepper, LiquidCrystal, SD, ArduinoJson, ArduinoMqttClient, plus the
AVR core's own Wire, SPI, EEPROM, SoftwareSerial and HID.

## ESP32

Start with **ESP32Info** to read chip and memory details without wiring an LED.
Choose **All ESP32** or a specific chip in **Boards**, then select the exact model.
**Install support** downloads the Espressif tools once for the whole family.
The built-in catalog covers all 423 selectable definitions in Arduino-ESP32 4.0.0.
Open **Board → Board options…** to see the menus provided by the installed core for the
selected board, such as flash, partitions, PSRAM and USB settings. For an offline deployment,
the [ESP32 portable build](docs/releasing.md#build-an-offline-esp32-package) includes the
complete ESP32 SDK.

Kiln builds Arduino C++ projects for Raspberry Pi Pico, Pico W, Pico 2 and Pico 2 W.
The Boards sidebar links to the matching MicroPython firmware and BOOTSEL instructions.
To transfer or run MicroPython scripts, use [mpremote](https://docs.micropython.org/en/latest/reference/mpremote.html).

Hold **Alt** and click for another caret, or press **Ctrl+D** to select the next same word.
**Ctrl+Shift+[** folds a block and **Ctrl+Shift+]** opens it. When Git leaves a conflict in a
file, a bar above the editor offers Keep mine, Keep theirs and Keep both. Formatting on save and
code ligatures are off until you turn them on in **Preferences**.

If a file changed both in Kiln and outside it, Kiln asks which version to keep.

In a project, **Ctrl+P** opens a file by name. **Outline** (**Ctrl+Shift+O**) lists functions,
types and variables in the current file or project. **Structure** below Explorer keeps the
current file's hierarchy in view, including class members and namespace contents. Click a
symbol to jump to its line.

**Preferences → Appearance** includes workbench and independent editor themes. Graphite and
Midnight are dark, Paper and Linen are light, and High contrast is also available.

[ESP32 walkthrough and compatibility](docs/wiki/ESP32.md)

## Memory, size and history

![Flash and RAM by symbol](assets/screenshots/screenshot-memory.png)

Open **History** and choose one board or environment. Kiln filters the last 30 recorded
builds to that target, so switching from a Nano to a Mega won't distort the graph.
Expand a row to see which symbols grew or shrank. **Copy measurements** gives you a
spreadsheet-ready table of timestamps, flash, RAM and build times without project paths
or symbol names. Open **Memory** for a breakdown of the current build.

## Serial, plots and debugging

![The serial monitor](assets/screenshots/screenshot-serial.png)

- **Serial** opens a monitor with a time column, a line filter, a hex view, and Copy and
  Save; it reconnects by itself after a board is unplugged.
- **Plotter** draws numbers the sketch prints, either `name:value` pairs or bare numbers.
- **Debug** with F5 runs an AVR sketch on Kiln's own simulator: no board, no probe and no
  `avr-gdb`. Click beside a line number (or press F9) for a breakpoint, F5 to run to it, F10
  to step to the next mapped line. With GDB, use F11 to step into a call and Shift+F11 to step out. The editor marks the line the
  program is on, and the panel shows pins, registers and the serial output. Breakpoints are
  kept with the session.
  With `avr-gdb` installed, **Simulator + GDB** debugs the same simulated board through it
  and adds variables and watch expressions; **Debug server** connects to a probe behind a GDB
  server such as OpenOCD.
- **Verify** answers from the last build when nothing has changed (the inputs and artifacts
  are kept per target in `.kiln/stamp.json`). **Rebuild** (Ctrl+Shift+R) compiles anyway,
  which is also how a library changed outside the project is picked up.

## The assistant

Kiln can answer questions about the project and make changes with your approval.

1. Open **Preferences → AI assistant** and add a provider. The **AI assistant** button in the
   title bar opens the panel after setup.
   Any OpenAI-compatible endpoint works, including a local one, or Anthropic.
2. Keys live in the system keychain or in environment variables, never in the provider file.
3. **Ask** reads, **Edit** proposes diffs you accept or discard hunk by hunk, and **Agent**
   can write files and run builds. Uploading, deleting files and installing packages always
   pause for **Allow once**.

External agents can use the same tools over MCP. Follow the
[worked Blink example](docs/mcp.md#from-a-sketch-to-a-verified-board) to check
pin use, simulate serial output, review an upload and test the physical board.

For a build-only check from the repository root, run the following command.

```sh
kiln call verify_matrix '{"targets":["arduino:avr:uno","arduino:avr:nano:cpu=atmega328"]}' --project examples/Blink
```

The JSON includes one result per board. A failed target gives the command a
nonzero exit status. For Arduino uploads, `kiln build --upload --verify` accepts
the same `--project`, `--fqbn` and `--port` options and prints one JSON report.
Bind uploads to a unique device with `--usb-id`. For MicroPython, review
`kiln call micropython_plan '{}' --project .` first and pass its top-level
`--sha256` digest when uploading.

No live model provider was tested while building this release, so check the endpoint you
intend to use before relying on it.

## Device workflows

- **Dashboard → Devices** identifies a board by its USB serial number when available.
  Save the target, port identity and baud rate in **Builds**.
- **Serial lab** saves commands, checks a sequence of messages and stops recordings on a trigger.
- **Components** finds sample projects by part, library or signal. **Wiring** overlays sketch pin use and exports a table.
- **ESP32** inspects a project partition CSV and the latest serial trace.
- **Releases** checks archived images before restoring supported Arduino and PlatformIO firmware. Inspect UF2 files offline and review original Pico transfers in the desktop.
- **MicroPython** opens a project containing `main.py`. Verify uses host Python 3 for syntax checking.
  Upload previews the module list before mpremote stages and verifies each file. Back up the board first.

See the [workbench guide](docs/WORKBENCH.md) for supported recipes and the
[developer guide](docs/DEVELOPING.md) for reproducible tests.

## Configuration

Settings live in the platform's configuration folder, in a file called `settings.toml`:

| Platform | Path |
| --- | --- |
| Windows | `%APPDATA%\kiln\kiln\config\settings.toml` |
| Linux | `~/.config/kiln/settings.toml` |
| macOS | `~/Library/Application Support/studio.kiln.kiln/settings.toml` |

Change them from **Preferences** in the window; the file is written for you. The values
worth knowing:

| Setting | What it does |
| --- | --- |
| `arduino_cli` | Path to the Arduino CLI to use instead of the bundled one |
| `board` | The selected board, as an FQBN such as `arduino:avr:uno` |
| `baud_rate` | The monitor's default speed |
| `theme`, `density` | Dark, light or high-contrast, and how tight the layout is |
| `build_jobs` | How many compiler jobs to run at once; zero means one per core |
| `platformio_allow_package_installs` | Whether a PlatformIO build may download packages |
| `use_language_server`, `language_server` | Whether `clangd` runs, and which one to run |
| `debugger`, `debug_server` | The `avr-gdb` to use, and the `host:port` of a probe's GDB server |

Each project keeps its own state in a `.kiln` folder: the build, the session, the recorded
sizes and the stamps that make an unchanged verify instant. Keep this folder private. It may include unsaved work, build outputs and session data.

## Command line

The same analysis works without a window; add `--json` for scripts.

```bash
kiln doctor --project path/to/project     # exit code 1 when it cannot build
kiln pins --project path/to/project       # pins in use and any conflicts
kiln memory --project path/to/project     # needs an earlier build
kiln explain < build.log                  # compiler output or an ESP crash
kiln ports                                # needs no project
kiln call                                 # list the tools agents get
kiln mcp --stdio --project path/to/project
```

## Troubleshooting

| What you see | What to do |
| --- | --- |
| "The bundled toolchain is still being prepared" | Wait for the progress bar; builds start when it finishes |
| "Setup failed" | Choose **Retry setup** in Toolchains. If it fails again, set another Arduino CLI path in Preferences > Tools |
| A board shows "needs download" | Choose **Install support** on that board; this one step needs a network connection |
| "Choose the port your board is on" | Plug the board in, then pick its port in the header; install the USB driver for clone boards |
| Windows warns about an unknown publisher | Expected: the build is unsigned |
| The sketch compiles but the board does nothing | Check the baud rate matches the sketch, and press the reset button after uploading |
| Upload fails with "port busy" | Close the serial monitor, or any other program using that port |

Preferences > Tools shows where each tool was found. A damaged `settings.toml` is copied to
`settings.invalid.toml` and Kiln starts with defaults rather than failing. The
[wiki](https://github.com/anand34577/kiln/wiki) covers each of these with more detail.

## Documentation

- [Wiki](https://github.com/anand34577/kiln/wiki): installation, first sketch, boards,
  debugging and troubleshooting, written for someone new to the project
- [Quick start](docs/quick-start.md): the dashboard, tests without hardware, and daily tasks
- [MCP and agents](docs/mcp.md): all 45 tools, approvals and client setup
- [Plugins](docs/plugins.md): sandboxed WebAssembly commands
- [Releasing and updates](docs/releasing.md): packaging and the update feed
- [Third-party inventory](docs/THIRD-PARTY.md): every bundled tool and library, with versions
- [Developing Kiln](docs/DEVELOPING.md): building from source, tests, packaging
- [Architecture](docs/ARCHITECTURE.md), [technical decisions](docs/TECHNICAL_DECISIONS.md),
  [interface guidelines](docs/UI_UX_GUIDELINES.md),
  [roadmap](docs/FEATURE_ROADMAP.md)

## Contributing

Bugs and ideas are welcome through the issue forms. Read [CONTRIBUTING.md](CONTRIBUTING.md)
before a pull request: it lists the commands CI runs, the style the code follows, and how the
window is tested offscreen. Security problems go through
[private reporting](SECURITY.md), not a public issue.

## Licence

Kiln is licensed under `GPL-3.0-only`; see [LICENSE](LICENSE). Bundled tools and libraries
keep their own licences, listed in [the third-party inventory](docs/THIRD-PARTY.md).

The name and icon were chosen to stay independent of Arduino's trademarks.

## What is not finished

- No build is signed or notarized.
- Uploading, hardware debugging with a real probe, and PlatformIO's test runs have not been
  exercised on physical hardware in this release. The GDB paths (a probe, or a simulated
  board behind `avr-gdb`) have unit tests but no recorded end-to-end run; the built-in
  simulator has one, on a real compiled sketch.
- Multiple monitors on two boards, log rotation, and matching a re-enumerated port by serial
  number are incomplete.
- With a screen reader active, typing in files of 5,000 lines or more is slower.
- The Linux and macOS packages have not been run by hand.
