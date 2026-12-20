# Memory, serial and the plotter

Three views answer the questions a sketch raises after it compiles: what is it using, what is
it saying, and what are the numbers doing over time.

## Memory

**Memory** in the bottom dock splits the program by symbol into flash and RAM.

- **Flash** is the code and the constants. The treemap is sorted by size, biggest first, so the
  thing eating your space is the thing you see.
- **RAM** is the variables that exist before `setup()` runs. It is usually small and it is the
  number that bites: a sketch at 80% of RAM can still fail at run time when `String`
  concatenation needs more.
- Your own code is one colour, the core and the libraries are another. That division is the
  useful one: if 90% of the bar is someone else's code, the fixed cost is the framework, and
  your changes will only ever move the small part.

Click a tile that belongs to your code to jump to the symbol. Hover for the exact byte count.

The list beside the map is the same data with names, which is what you want when you are
looking for one particular function rather than the shape of the whole program.

![Flash usage by function in Kiln](../../assets/screenshots/screenshot-memory.png)

### History

Choose a board or PlatformIO environment to isolate its builds. Use **Copy measurements**
and paste into a spreadsheet to chart Unix timestamps, flash and RAM in bytes, and build
time in milliseconds. Blank cells mean a measurement was unavailable. The clipboard
omits paths, project names and symbols.


**History** keeps the last 30 builds that had size data, and draws three trends: flash, RAM
and how long the build took. Under the chart, each build expands to the symbols that changed
size since the build before it for the same board:

```
    +128 B    Flash · String::reserve
     -64 B    Flash · float::sqrt
```

That is the fastest way to answer "what did I just add 2 kB for". A build that grew is also
called out beside the size figures in the build panel, so you see it without opening History.

The history lives in `.kiln/history.json` inside the project. Delete it and the trend starts
again.

## Serial

![Board selection and serial readings](../../assets/screenshots/screenshot-serial.png)

**Serial** in the bottom dock opens the port at the speed in the header.

- **Baud rate** must match `Serial.begin(115200)` in the sketch. This is the single most common
  reason a monitor shows nothing or shows `????`.
- **Times** adds a column with the time since the first byte, which is how you see that a
  sensor answers in 40 ms rather than 4 ms. It is hidden in hex view.
- **Hex** switches the whole view to bytes and offsets, for binary protocols and for checking
  that a device sends what its datasheet claims.
- **Filter lines** keeps only the lines containing the text you type. It does not touch what
  was received, so clearing the filter brings the rest back.
- **Save…** writes the log to a file, and the copy button takes what is shown. That is how you
  leave a board running overnight and read the result in the morning.
- Type in the box at the bottom to send, with the line ending chosen in the header: some
  sketches only parse on a newline.

If the board is unplugged, the monitor says so and reconnects when it comes back, rather than
sitting there looking alive.

## Plotter

**Plotter** draws the numbers the sketch prints. Two formats are understood:

```
temperature:23.4
humidity:51
```

or bare numbers, one per line:

```
23.4
51.0
```

`name:value` pairs become separate traces with their own legend and scale; bare numbers become
one trace. `pause` freezes the view so you can read a spike, and clearing the plot does not
clear the serial buffer.

For anything with two or more changing values, use the named form: it is the difference
between a plot you can read and a plate of spaghetti.

## Tests

**Tests** compiles the sketch and runs it on the simulated Uno:

- **A0** sets what the analog input reads, from 0 to 1023, so a sketch that samples a sensor
  can be exercised without one.
- The text box, labelled **Expected serial text (optional)**, is what the run waits for, such as
  `led:1`. The run passes when the sketch prints it, and reports the output it captured when it
  does not.
- **Build & simulate** starts the build and runs it; **Verify sketch** only compiles.

A run that never prints the text ends on its own budget of cycles, so a sketch that prints
nothing still finishes and tells you what it did print.
