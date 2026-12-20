# ESP32 boards

## First build

1. On the welcome screen, open **ESP32Info**. Kiln creates a personal copy and opens **Boards**. For an existing Arduino sketch, open **Boards** and change **All boards** to **All ESP32**.
2. Pick your chip in the dropdown, or search for the board name. For example, try `XIAO ESP32-S3`. Choose the exact board revision. The generic ESP32 Dev Module is an initial choice for classic ESP32 hardware only.
3. Select **Install support · esp32:esp32** if offered. This fetches the stable Espressif index and installs the compiler, Arduino core and chip libraries. Allow several gigabytes of disk space and keep the network connected. The installation is shared across Espressif boards. You can close the package window while it runs.
4. Once the board is ready, click **Load board options**. Start with the defaults. Change flash size, partition scheme, PSRAM, CPU speed, upload speed and USB options only as appropriate for your board. Available choices come from the installed core. **Reset board options** clears overrides.
5. Press **Verify**. Compilation needs no USB connection. Use **Build & pin versions** to record the core and library versions for a shared project.

## Read your board's details

Connect the board with a data cable, choose its port, then press **Upload**. Open **Serial** at **115200** baud. ESP32Info reports the chip model, revision, number of cores, CPU speed, flash, free heap and PSRAM every two seconds. It uses no LED, Wi-Fi credentials or external sensor. Missing or disabled PSRAM can report zero.

## Which chips are included?

Kiln includes the 423 selectable board definitions from [Espressif Arduino-ESP32 4.0.0](https://github.com/espressif/arduino-esp32/releases/tag/4.0.0). The standard package covers classic ESP32, S2, S3, S31, C3, C5, C6, H2 and P4. The board list also includes **Arduino Nano ESP32** from Arduino's separate `arduino:esp32` package. Check the full board ID to distinguish duplicate names.

ESP32-C2, ESP32-C61 and the generic family discovery entry are hidden in this stable board package. They are excluded from the selectable snapshot. Kiln also reads installed Arduino platforms, so additional visible board IDs supplied by a custom or newer core can appear. See [Espressif's chip support table](https://docs.espressif.com/projects/arduino-esp32/en/latest/getting_started.html) for build requirements.

The catalog works offline. The first installation needs internet access. Existing PlatformIO projects use the targets and package versions in their own `platformio.ini`.

## Troubleshooting

| Symptom | Next step |
| --- | --- |
| A model is listed but unavailable | Select the board and install support. An older installed core may need updating. |
| Verify reports an unknown option | Reset board options and reload the menus for the installed core. |
| A sketch references an undefined LED or A0 | Try ESP32Info. Check the exact board's schematic before adapting examples. |
| The port changes after upload | Select the new port, then reopen Serial. Check the board's USB mode and CDC settings if offered. |
| No serial text | Check 115200 baud and the correct USB connector. Close other programs using that port. |
| A debug session needs a probe | Choose **Debug server** and use a GDB server compatible with the board. The built-in AVR simulator cannot run ESP32 firmware. |

## Working with an agent

Ask “Find the XIAO ESP32-C3 and S3 boards, show which are installed, then verify this sketch for both without uploading.” The agent can inspect board options and use a build matrix. Review any package installation or upload request before approving it.
