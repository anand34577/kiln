# Build and test your first sketch

Kiln brings the editor, compiler, simulator and serial monitor into one desktop window.
Start with an Arduino Uno sketch. You can run this first test offline without a board.

1. [Download Kiln](https://github.com/anand34577/kiln/releases/latest) and let the bundled tools finish setting up.
2. Choose **Try Blink** and leave **Arduino Uno** selected.
3. Open **Tests**, enter `led:1` under **Expected serial text** and choose **Build & simulate**.
4. Look for a pass. Change the expected text to `led:2` and repeat to see how a failed test looks.

![The Kiln editor showing a compiled sketch and memory usage](../../assets/screenshots/screenshot-editor.png)

## What would you like to do?

| Goal | Guide |
| --- | --- |
| Install Kiln and connect a real board | [Getting started](Getting-Started) |
| Check an ESP32 board without external wiring | [ESP32 boards](ESP32) |
| Choose a processor or pin a version | [Boards and cores](Boards-and-Cores) |
| Try a sensor example without changing the original | [Libraries](Libraries) |
| Send firmware to a device | [Building and uploading](Building-and-Uploading) |
| Pause a sketch and inspect its state | [Debugging](Debugging) |
| Track firmware growth and graph readings | [Memory, serial and the plotter](Memory-Serial-and-Plot) |
| Ask for a code review or test | [MCP and agents](../mcp.md) |
| Resolve a missing port or failed upload | [Troubleshooting](Troubleshooting) |

## More from Kiln

Explore the [dashboard and daily workflows](../quick-start.md) or see [what changed](Changelog).
