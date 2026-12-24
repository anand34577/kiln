# Troubleshooting

Find the sentence you are looking at in the first column, and do what the second says.

## Starting up

| What you see | What it means, and what to do |
| --- | --- |
| "The bundled toolchain is still being prepared" | The copy is running. Wait for the progress row in **Toolchains**; builds start when it finishes. The first copy takes a few seconds and about 340 MB. |
| "Setup failed" | The copy stopped, usually from a full disk or an antivirus holding a file. Free some space, then choose **Retry setup** in **Toolchains**. If it fails again, set another Arduino CLI path in **Preferences > Tools**. |
| Windows: "Windows protected your PC" | The installer is unsigned. Check the release source and SHA256SUMS. Stop if the source or checksum is unexpected. |
| The window opens and closes | Start it from a terminal (`kiln`) so the message it prints is visible, and open an issue with that text. |
| "Preferences could not be read" | The `settings.toml` was damaged. Kiln keeps it as `settings.invalid.toml` and starts with defaults, so nothing is lost except the settings. |

## Building

| What you see | What it means, and what to do |
| --- | --- |
| A board shows **needs download** | Its core is not installed. Choose **Install support**; this step needs a network connection. |
| "Platform 'arduino:avr' not found" | The bundled toolchain is not in use and the system `arduino-cli` has no core. Open **Preferences > Tools** and check which CLI Kiln found; if the bundled one is shown as failed, **Toolchains > Retry setup**. |
| "Nothing has changed since the last build" | That is Verify answering from the record, not an error. Edit something, or press **Rebuild** (Ctrl+Shift+R). |
| A build that should fail passes | Rebuild once. An unchanged project is answered from the last build; a library changed outside the project is invisible to that record. |
| `fatal error: X.h: No such file or directory` | A library is missing. **Problems** names the library that usually provides that header. Install it from **Libraries** in the sidebar. |
| `undefined reference to ...` | A function is declared but its code was not compiled in. Usually a missing library, or a `.cpp` file that is not in the sketch folder. |
| Compiles in the Arduino IDE, not here | Compare the board and the options in **Boards**. A Nano with the old bootloader, or an ESP32 with a different partition scheme, is a different build. |
| It builds, then says the sketch is too big | Look at **Memory** and see what dominates. The core and the libraries are a fixed cost; `String`, `float` formatting and `Serial.print` of long strings are the usual suspects in your own code. |
| The build stops on its own | Something cancelled it: a second Verify, a port change, or closing the project. Press Verify again. |

## Uploading

| What you see | What it means, and what to do |
| --- | --- |
| The port list is empty | See [below](#the-port-list-is-empty). |
| "Choose the port your board is on" | No port is selected in the header. Plug the board in and pick it. |
| `avrdude: ser_open(): can't open device` or "port busy" | Another program holds the port: a serial monitor, the Arduino IDE, or a second copy of Kiln. Close it and press Upload again. |
| `avrdude: stk500_recv(): programmer is not responding`, or "not in sync" | The classic clone-Nano bootloader mismatch. Open **Board → Board options…** and choose **ATmega328P (Old Bootloader)**. Also try another USB cable: charge-only cables are common. |
| Upload works, sketch does not run | Press the board's reset button after the upload. On a board with a pin wired to the reset line, the program may be held in reset. |
| Upload to an ESP32 fails at "connecting" | Hold the BOOT button while the upload starts, release when the dots begin. Some boards need that on every upload. |
| It uploads to the wrong board | Check the port in the header; two boards on a hub can swap names. Unplug the other one. |

## Talking to the board

| What you see | What it means, and what to do |
| --- | --- |
| Nothing in the monitor | The baud rate must match `Serial.begin(...)` in the sketch. Check the port, and press the reset button: the sketch only prints from `setup()` onwards. |
| `????` or odd characters | Same answer: the baud rate is wrong, most often 9600 against a sketch using 115200. |
| The monitor disconnects on upload | Expected: the port is closed for the upload and reopened afterwards. |
| "No line matches the filter" | The filter box has text in it. Clear it. |
| The plot is empty | The plotter reads numbers. `name:value` pairs or one number per line; a sentence with a number in it is not a trace. |
| The board resets when the monitor opens | Many boards do that on purpose: opening the port toggles DTR. If the sketch needs to survive it, wait a second after connecting. |

### The port list is empty

Work through these in order; each one is quick.

1. **The cable.** Charge-only USB cables have no data wires. Try a cable you know carries data.
2. **The driver.** Clone boards with a CH340 or CP2102 chip need a driver on Windows. Device
   Manager shows an unknown device with a yellow mark until it is installed.
3. **Another program.** The Arduino IDE, a terminal program or a second Kiln may hold the port.
   Close them.
4. **The board.** Some boards need a moment after plugging in, and some need the USB port rather
   than a hub. Try another port on the machine.

## Debugging

| What you see | What it means, and what to do |
| --- | --- |
| "The build failed, so there is nothing to debug yet" | Fix the compile error first. |
| F5 does nothing at all | Check you are on an Arduino project with an AVR board selected. The Debug panel says which place it will use. |
| The program never reaches the breakpoint | The line produced no code, or that branch never runs. Break on the first line of `loop()` instead; the breakpoint list shows the address each line resolved to. |
| Variables are missing | The built-in simulator does not read variables. Install `avr-gdb` and choose **Simulator + GDB**. |
| "Fault" in the simulator | The program did something the machine cannot do, such as a stack overflow. The message says which; the usual cause is a large local array or a missing `return`. |

## Assistant and tools

| What you see | What it means, and what to do |
| --- | --- |
| "No provider configured" | Open **Preferences → AI assistant** and add a hosted or local model provider. |
| "Unauthorized" from a provider | The key is wrong or has no credit. The key is in the system keychain; remove it and add it again. |
| The board does not appear at all | Run **Guided first upload** from the command palette (Ctrl+K). On Windows it says which driver is missing and links to it. Otherwise try another cable: many only carry power. |
| The assistant wants to upload something | That is the approval working. It always asks before uploading, deleting or installing. |
| Diagnostics do not appear while typing | `clangd` is not installed or not found. Use **Install clangd** on the start screen or in **Preferences > Tools**: Kiln downloads the official clangd binary, checks it against the published digest and sets it up. Kiln also finds PlatformIO's own clangd; without it Kiln still explains build errors after a build. |

## When nothing above fits

Choose **Check setup…** from the project menu at the top left, or **Check setup** in the command
palette (Ctrl+K), or run `kiln doctor --project <folder>` in a terminal. It checks the toolchain,
the board support, the port and the project, and prints a fix for whatever is wrong. It changes
nothing.

If that comes back clean, open an issue with:

- the version from **About**,
- your operating system,
- what you did, step by step,
- the Output tab, with any key or private path removed.

A problem that looks like a security hole goes through
[private reporting](https://github.com/anand34577/kiln/security/advisories/new), not a public
issue.
