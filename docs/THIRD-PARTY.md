# Third-party inventory

Everything Kiln redistributes when it ships the offline starter kit, with the exact
versions in `target/starter/manifest.json`, the upstream home of each component, and
the notice work that is still open. This is an engineering inventory, not a legal
opinion: whoever publishes a build has to sign off on it.

Kiln itself is `GPL-3.0-only` (see [LICENSE](../LICENSE)).

## Bundled toolchain

| Component | Version | Upstream | License file in the kit |
| --- | --- | --- | --- |
| Arduino CLI | 1.5.1 (`arduino-cli_1.5.1_Windows_64bit.zip`) | https://github.com/arduino/arduino-cli | `starter/LICENSE.txt`: GPL-3.0 |
| Arduino AVR core | `arduino:avr@1.8.8` | https://github.com/arduino/ArduinoCore-avr | none |
| AVR toolchain (avr-gcc) | 7.3.0-atmel3.6.1-arduino7 | https://github.com/arduino/toolchain-avr | none |
| avrdude | 8.0.0-arduino1 | https://github.com/avrdudes/avrdude | none |
| arduinoOTA | 1.3.0 | https://github.com/arduino/arduinoOTA | none |

The kit is produced by `tools/starter.py`, which downloads the Arduino CLI release named
above, checks its SHA-256 (`fabe42e0eb…` for Windows), installs the core and libraries with
`ARDUINO_DIRECTORIES_*` pointed at the kit, compiles a sketch that includes every bundled
library, and only then writes `manifest.json`.

## Bundled libraries

| Library | Version | Upstream | License file in the kit |
| --- | --- | --- | --- |
| Servo | 1.2.2 | https://github.com/arduino-libraries/Servo | `LICENSE.txt`: LGPL-2.1 |
| Stepper | 1.1.3 | https://github.com/arduino-libraries/Stepper | none |
| LiquidCrystal | 1.0.7 | https://github.com/arduino-libraries/LiquidCrystal | none |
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

Every crate comes from crates.io and is compiled into `kiln.exe`
(40 crates of Kiln code over roughly 400 transitive dependencies, recorded in
`Cargo.lock`). They are permissively licensed (MIT, Apache-2.0, Zlib, BSD-2/3-Clause,
Unicode-3.0); no crate in the current graph is copyleft. A machine-checked list is not
generated yet — see the open work below.

## Obligations of a public release

1. **License texts.** Ship the GPL-3.0, LGPL-2.1, MIT and both OFL texts with the files they
   cover. The kit carries four of them; the CLI's GPL-3.0 text is at the kit root.
2. **Corresponding source for GPL components.** Arduino CLI, avrdude, avr-gcc and the SD
   library are GPL. Either ship the sources or provide a written offer valid for three years,
   and state where each version can be obtained. The exact tags are in the table above.
3. **LGPL components** (Servo, ArduinoMqttClient) must keep their notices and stay
   replaceable: they are shipped as source in the kit, which satisfies this, provided the
   license texts travel with them.
4. **Fonts.** Keep the OFL files beside the `.ttf` files and do not rename the fonts.
5. **No local state.** `tools/starter.py` deletes `inventory.yaml`, `tmp`, `internal` and
   `staging` from the kit so no installation identifier, cache or download leaks into an
   archive. Re-check after changing the script.

## Open work

- Add the missing notices to the kit: Stepper and LiquidCrystal ship no license file, and the
  AVR core, avr-gcc and avrdude ship no `COPYING`. `tools/starter.py` can write a
  `THIRD-PARTY.md` and the upstream texts into `target/starter` so every archive carries them.
- Generate the Rust dependency license list in CI (`cargo about` or `cargo deny`) and fail
  the release when a copyleft crate appears.
- Get the redistribution plan reviewed before the first public download, especially the
  written source offer for the GPL components.
