# Debugging

Debugging means stopping the program somewhere and looking at it. Kiln does that on a
simulated Uno, so you do not need a second board, a probe, or any debugger installed.

## What debugging needs

- A sketch that compiles. Press F5 and Kiln compiles for debugging first, and stops the
  program at its first instruction.
- An AVR board. The simulator implements the ATmega328P (Uno, Nano), the ATmega2560 (Mega) and
  their close relatives. Other chips still connect through a GDB server, described below.

## A first session

1. Open the sketch and put the caret on a line you care about, say the line that toggles the
   LED.
2. Press **F9**, or click just left of the line number. A red dot appears in the gutter.
3. Press **F5**. The first time, the sketch is compiled with debug information; after that an
   unchanged sketch starts immediately.
4. Press **F5** again to continue from the first instruction. At the breakpoint the Debug
   panel shows where it is.
5. Press **F10** to run the next line. The marker moves. Press **F5** to carry on until the
   breakpoint is hit again.

Each **Continue** runs for up to 32 million cycles by default, about two seconds of
simulated time on a 16 MHz Uno. If the cycle limit appears before your breakpoint,
press **F5** again to continue from the current instruction.

## The keys

| Key | What it does |
| --- | --- |
| F5 | Start debugging, or continue to the next breakpoint |
| F9 | Put or remove a breakpoint on the caret's line |
| F10 | Step to the next mapped line. GDB can step over calls |
| F11 | Step one mapped line, or step into a call with GDB |
| Shift+F11 | Continue in the built-in simulator, or step out with GDB |
| F6 | Pause a running program |
| Shift+F5 | Stop debugging |

## What the panel shows

- **Continue / Pause / Stop**, and a reset button that starts the program from the beginning.
- **The line it stopped on**, in words: a breakpoint, a step, or a fault.
- **Pins**: every pin the sketch uses, lit as the program sets it, with the history of each
  as a stepped line. A pin the sketch drives shows High or Low; an input shows the level you
  set for it, so you can test `digitalRead` without wiring a button.
- **Serial**: what the sketch printed so far, and a box to type back what `Serial.read()`
  will receive. **Stop when it prints** ends a run at the first line containing the text you
  enter, which is often quicker than setting a breakpoint.
- **Processor**: the program counter, cycles, stack pointer, status register and the 32
  registers.
- **Breakpoints**: each one with the address it resolved to. A breakpoint on a line that
  produces no code says so instead of silently doing nothing.

## Variables and expressions

The built-in simulator has no debug information to read variables from; it stops on lines and
shows the machine. To see variables, install `avr-gdb` (it ships with the Arduino IDE and with
PlatformIO's AVR toolchain) and choose **Simulator + GDB** instead of **Simulator** in the
Debug panel:

1. Open **Debug** in the left rail.
2. Under the start button, choose **Simulator + GDB**.
3. Start debugging. The same simulated board now runs behind GDB, and **Variables** and
   **Watches** appear while the program is stopped.
4. Type an expression in the watch box, such as `millis()`, `ledOn`, or `sensorValue / 4`, and
   press Enter or **Add**. Values that the compiler optimised away show their error instead of
   a value, which is GDB being honest.

Without `avr-gdb`, the Debug panel says so and leaves the variables sections out rather than
showing empty boxes.

## A real probe

For a board with a hardware debugger, such as an ESP32 with a J-Link or an STM32 with ST-Link:

1. Start the GDB server your probe needs, for example `openocd -f board/esp32-wrover-kit.yaml`.
2. In **Debug**, choose **Debug server** and enter the address it listens on, usually
   `localhost:3333`.
3. Tick **Write the program to the board first** if the board is not already running the build
   you are debugging.
4. Start debugging.

Kiln speaks GDB's protocol to that server: breakpoints, stepping, the call stack, variables and
registers all work as they do with the simulator. This path needs a probe on your desk, and it
has not been exercised on real hardware in this release; if it misbehaves, the Output tab and
the GDB messages inside it are what a bug report needs.

## When F5 does nothing

| What you see | Why, and what to do |
| --- | --- |
| "The build failed, so there is nothing to debug yet" | Fix the compiler error first. Debugging needs a binary. |
| "No build backend is available for this project" | The project has no Arduino or PlatformIO marker. Open a sketch folder. |
| The program never reaches the breakpoint | The line produced no code, or the branch never runs. Break on a line you can see executing, such as the first line of `loop()`. |
| It stops at a line you did not set | A `delay()` or a library function inlined code from your file. The breakpoint list shows the address each one resolved to. |
| The simulator stops with "Fault" | The program did something the machine cannot do: a stack overflow, an out-of-range jump, an invalid instruction. The message names which. |

## Why the simulator exists at all

Because the alternative is worse. A real probe costs money, needs wiring, and only works for
chips that support it. `avr-gdb` needs a separate install and a GDB server beside it. The
simulator runs the compiled AVR machine instruction by instruction, so a breakpoint and a step
work on any machine that can run Kiln, and the pins, registers and serial output are as real
as the compiler made them.

It is not a perfect emulator: timing is instruction-accurate but peripherals are simplified,
so a sketch that depends on a sensor's exact timing may behave differently. For logic errors,
which is what most sketches have, it is enough.
