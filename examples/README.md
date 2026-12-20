# Examples

- `Blink/` is a standard Arduino sketch. Open the folder, select an FQBN such as `arduino:avr:uno`, and choose a port.
- `ESP32Info/` prints the chip model, revision, cores, CPU speed and memory every two seconds at 115200 baud. Select the exact ESP32 board before uploading. It needs no LED, sensor or network.
- `PlatformIOBlink/` is a PlatformIO project with an `uno` environment. Open the folder and select the environment in the toolbar. In Tests, filter to `test_blink` and choose Simulate AVR to check the LED interval and timer rollover without a connected board. Run tests can upload firmware to the board.

The two Blink examples print `led:1` and `led:0`, which the serial plotter recognizes as a named series. Building requires the corresponding core or PlatformIO platform to be installed. Uploading is never performed by the test suite.

PlatformIO build-like commands are blocked by default because `pio` may download packages into the user profile. Review `platformio.ini`, enable **Allow PlatformIO builds and package downloads** in Kiln Settings, save, and restart Kiln before building this example. Arduino cores and PlatformIO packages are not installed by the test suite.
