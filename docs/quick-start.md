# Quick start

Kiln 0.4 · Windows x64. The same first run works on Linux and macOS, where the release
archive is unpacked instead of installed.

## First run on a computer with no Arduino tools

1. Run the installer, or extract the portable ZIP to a writable folder and start `kiln.exe`.
   No Rust, no Arduino IDE and no Arduino CLI are needed.
2. The first launch copies the bundled Arduino toolchain into your user data folder and shows
   progress in **Toolchains**. It is about 340 MB, takes a few seconds, and happens once.
   **Retry setup** appears if it stops partway.
3. Choose **Try Blink**. Kiln creates a working copy in your sketchbook; your own projects
   open through **Open folder**.
4. Leave the board as **Arduino Uno** and press **Verify**. The status bar reports the flash
   and RAM the sketch uses. **Memory** in the dock shows what fills them.
5. In **Tests**, type `led:1` as the expected serial text and choose **Build & simulate**.
   The sketch runs on a simulated Uno, so this works with no board attached. Change the text
   to something else to see how a failure reads: the expectation, the output received and the
   cycles run.

Uploading is a separate, deliberate step: plug the board in, pick its port in the header, and
press **Upload**.

## What is bundled, and what needs a download

| Component | Bundled | Needs a network |
| --- | --- | --- |
| Arduino CLI 1.5.1 | yes | — |
| Arduino AVR core 1.8.8, avr-gcc 7.3.0, avrdude 8.0 | yes | — |
| Servo, Stepper, LiquidCrystal, SD, ArduinoJson, ArduinoMqttClient | yes | — |
| The AVR core's own libraries (Wire, SPI, EEPROM, SoftwareSerial, HID) | yes | — |
| ESP32, ESP8266, RP2040, SAMD, SAM, megaAVR, Renesas cores | no | **Install support** on the board, or **Boards Manager** |
| PlatformIO and `pio` | no | Install Python and PlatformIO Core, then set the path in Preferences > Tools |
| `clangd` for the language server | no | Install it and put it on `PATH`, or set its path |
| `avr-gdb` for hardware-style debugging | no | Comes with PlatformIO's AVR toolchain; the built-in simulator needs nothing |
| USB drivers for clone boards | no | Install the CH340/CP210x driver for your board |

The offline promise covers Arduino AVR builds. Anything else is a download you start, and the
board list says so before you try.

Storage, measured from the 0.3.0 Windows package: 67.7 MB installer or 115.1 MB portable ZIP,
about 405 MB unpacked, plus about 340 MB for the private copy of the toolchain on first launch.

## The dashboard

The tab strip above the editor opens **Dashboard**, which holds the device and project tools
that are not part of writing a sketch:

- **Devices** remembers names against unique USB vendor, product and serial numbers. Automatic
  matching is for the primary device. If a board has no unique ID, check its port by hand
  before uploading. The optional second board stays independent in the Serial dock.
- **Builds** saves local profiles for target, USB identity, baud, warnings and memory limits.
  **Apply** switches settings; Kiln restores the active profile when you reopen the project. A
  pinned Arduino target takes precedence. Add each target to the matrix and choose **Verify
  all** to build them one after another without uploading; the starting target is restored
  afterwards. Over-budget results are warnings.
- **Serial lab** records primary input with arrival times into a new `.krec` file. Stop the
  recording and disconnect the monitor to replay it. A replay clears the display and plot.
  Captures are limited to 32 MiB and 500,000 reads. Use **Log A** or **Log B** for long,
  untimed raw recordings; nothing rotates automatically and logs may contain secrets.
- **Protocol inspector** accepts a space-separated hex frame or the latest read. JSON lines
  need a newline. The Modbus RTU decoder checks the frame CRC. A custom layout looks like
  `id:u8 temperature:i16le` with `01 FF FF`. A read can contain partial frames.
- **Wiring** maps a component signal to a header pin and highlights shared or restricted
  pins. It is a static scan of the active file; use the Pins sidebar for the whole project,
  and check the hardware documentation.
- **Power** estimates duty cycle, average battery current and runtime from the figures you
  enter.
- **MQTT** connects on demand: hostname, TLS, a subscription filter, text payloads, QoS 0 and
  optional username/password over TLS. Anonymous plain TCP is for trusted local testing. The
  display keeps 250 messages and previews the first 4096 bytes of each.
- **Secrets** stores named values in the system keychain and provides a temporary
  `kiln_secrets.h` for the build. It needs compiler include-path support, and leaves the
  header in the temp directory if Kiln is killed. Only use it on trusted projects.
- **Releases** saves the top-level firmware files of the last successful build with its target,
  time, size, Git HEAD and a SHA-256 manifest, up to 64 MiB. Git HEAD does not capture
  uncommitted edits.
- **Deploy over HTTPS** PUTs a raw application `.bin` to firmware that accepts it, with an
  optional bearer token. Redirects are disabled. A successful response only means the server
  took the file; check the version on the device.

## Testing without a board

Two ways, both offline:

- **Arduino, Tests > Build & simulate.** Compiles the open sketch for the chosen AVR board and
  runs the last successful build on Kiln's simulator. Give an expected serial string to turn it
  into a pass/fail check. The simulator stops after 160 million cycles or 256 KiB of output.
- **PlatformIO, Tests > Simulate AVR.** Copy `examples/PlatformIOBlink` somewhere writable, open
  it, enable PlatformIO builds in Preferences for that project, filter to `test_blink` and
  choose **Simulate AVR**. Both Unity tests should pass. **Run tests** uses PlatformIO and can
  replace firmware on a connected board.

The simulator covers the ATmega328P (Uno, Nano) and ATmega2560 (Mega). It has no PWM levels on
pins, timers beyond 0 to 2, extra serial ports, or devices on I2C and SPI.

## Everyday shortcuts

| Keys | Action |
| --- | --- |
| Ctrl+K | Search commands, files and recent projects |
| Ctrl+R, Ctrl+U | Verify, upload |
| Ctrl+Shift+M, Ctrl+Shift+L, Ctrl+` | Serial monitor, plotter, terminal |
| Ctrl+B, Ctrl+J, Ctrl+Shift+A | Sidebar, dock, assistant |
| F5, Shift+F5, F9 | Debug, stop, breakpoint |
| Ctrl+, and F1 | Preferences and the full shortcut list |

## Where things are kept

- Settings: Kiln's platform configuration folder (`settings.toml`), with the provider file
  `agents.toml` beside it.
- The private toolchain: Kiln's platform data folder, `arduino-v1`. Delete it to force a fresh
  copy from the kit beside the executable.
- Per-project state: `.kiln` inside the project (build history, sessions), plus
  `sketch.yaml` or `platformio.ini` for shared build settings. Commit the latter two; keep
  recordings, firmware archives and keys out of version control.
