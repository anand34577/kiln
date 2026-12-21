# Third-party inventory

The packaged kit includes the tools below. See `starter/manifest.json` for download
URLs and checksums for the CLI and libraries. The toolchain listing uses the Windows
archive as an example. Linux and macOS use native binaries.

Kiln itself is `GPL-3.0-only` (see [LICENSE](../LICENSE)).

## Bundled toolchain

| Component | Version | Upstream | License file in the kit |
| --- | --- | --- | --- |
| Arduino CLI | 1.5.1 (`arduino-cli_1.5.1_Windows_64bit.zip`) | https://github.com/arduino/arduino-cli | `starter/LICENSE.txt`: GPL-3.0 |
| Arduino AVR core | `arduino:avr@1.8.8` | https://github.com/arduino/ArduinoCore-avr | `LICENSE.txt` (LGPL-2.1) |
| AVR toolchain (avr-gcc) | 7.3.0-atmel3.6.1-arduino7 | https://github.com/arduino/toolchain-avr | none |
| avrdude | 8.0.0-arduino1 | https://github.com/avrdudes/avrdude | none |
| arduinoOTA | 1.3.0 | https://github.com/arduino/arduinoOTA | none |

The kit is produced by `tools/starter.py`, which downloads the Arduino CLI release named
above, checks its SHA-256 (`fabe42e0eb…` for Windows), installs the core and libraries with
`ARDUINO_DIRECTORIES_*` pointed at the kit, compiles a sketch that includes every bundled
library, and only then writes `manifest.json`.

The Linux and macOS starter kits also carry the portable CPython 3.12 distribution
from [Python Build Standalone](https://docs.astral.sh/python-build-standalone/).
The kit manifest lists the pinned archive and SHA-256. The distribution's included
notices stay with the files under `starter/data/kiln-python`.

## Bundled libraries

| Library | Version | Upstream | License file in the kit |
| --- | --- | --- | --- |
| Servo | 1.2.2 | https://github.com/arduino-libraries/Servo | `LICENSE.txt`: LGPL-2.1 |
| Stepper | 1.1.3 | https://github.com/arduino-libraries/Stepper | `LICENSE.txt` (LGPL-2.1) |
| LiquidCrystal | 1.0.7 | https://github.com/arduino-libraries/LiquidCrystal | `LICENSE.txt` (LGPL-2.1) |
| SD | 1.3.0 | https://github.com/arduino-libraries/SD | `LICENSE.txt`: GPL-3.0 |
| ArduinoJson | 7.3.2 | https://github.com/bblanchon/ArduinoJson | `LICENSE.txt`: MIT |
| ArduinoMqttClient | 0.1.8 | https://github.com/arduino-libraries/ArduinoMqttClient | `LICENSE.txt`: LGPL-2.1 |

The AVR core also brings its own libraries (`Wire`, `SPI`, `EEPROM`, `SoftwareSerial`, `HID`)
and its bootloaders and firmware images, which have no license file of their own in the
archive.

## Fonts

| Font | License | Shipped as |
| --- | --- | --- |
| Inter (variable) | SIL Open Font License 1.1 | `Inter-Variable.ttf` + `Inter-OFL.txt` |
| JetBrains Mono (variable) | SIL Open Font License 1.1 | `JetBrainsMono-Variable.ttf` + `JetBrainsMono-OFL.txt` |

Both OFL files are copied into the package by `tools/package.ps1`.

## Rust dependencies

Each package includes `starter/RUST-NOTICES.txt`. It lists registry dependencies
resolved for the host, their declared license expressions and links to the exact
versions. It includes the available top-level license and notice files from these
crates. The list also covers build and test dependencies. See `Cargo.lock` for the
full resolution.

## Source references

- [Kiln source and releases](https://github.com/anand34577/kiln/releases)
- [Arduino CLI 1.5.1](https://github.com/arduino/arduino-cli/tree/v1.5.1)
- [Arduino AVR core](https://github.com/arduino/ArduinoCore-avr)
- [Arduino AVR toolchain build files](https://github.com/arduino/toolchain-avr)
- [AVRDUDE sources](https://github.com/avrdudes/avrdude)
- [Arduino OTA sources](https://github.com/arduino/arduinoOTA)

The libraries and AVR core are distributed as source inside the kit. Their
individual source headers and notices apply. The CLI license is in
`starter/LICENSE.txt`. The toolchain executables are upstream builds. Source
references alone do not establish complete corresponding-source coverage for
each binary. Review the upstream patches, source archives and redistribution
terms when maintaining packages.
