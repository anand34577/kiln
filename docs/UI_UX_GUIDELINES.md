# Kiln desktop guidelines

Kiln is a workbench for embedded code: a native Rust (egui/eframe) app that people keep
open for hours. Neutral graphite chrome recedes around a darker editor, copper marks
actions, jade marks a live link, and measurements are monospaced. Nothing is shown twice.

## Window chrome

The window has no platform decorations; Kiln draws the chrome so it follows the theme.
There is one header. Do not add a second bar.

- The header is 44 points tall: project menu, link chip, Verify, Upload, command search,
  panel toggles, window buttons.
- Its empty area moves the window (`ViewportCommand::StartDrag`) and double-click
  maximises. Dragging a maximised window restores it first.
- Resize zones are 4 points along the edges and 14 at the corners, so they never cover a
  scrollbar or the close button. They are off while maximised.

## Layout

- Header, 48 point rail, 244 point sidebar, editor with its dock, optional assistant,
  26 point status bar. The smallest window is 940 by 620.
- Below 1120 points the command search collapses to an icon.
- The rail holds Explorer, Search, Source control, Debug, Outline, Boards, Pins and Tools,
  with Plugins, Boards and libraries, Libraries and Preferences at the bottom. Serial and the plotter live in the dock,
  next to the output they relate to.
- Each dock tab shows its own controls on the right of the tab strip.
- Side panels and the dock have no inner margin of their own; their content adds it, so
  rows and scrollbars can reach the edge.

## Visual system

Read every colour from `theme.rs`; never hardcode one in a view. The palettes are tuned
separately, and every text pair was measured at 4.5:1 or better.

- Surfaces step by lightness: chrome, panel, editor. Only dialogs and menus cast a
  shadow.
- Spacing comes from the `SPACE_*` tokens, radii from `RADIUS_*` (3, 5, 7, 10).
- Inter for the interface: 16 title, 13 body, 12 small, 11 meta, semibold for headings
  and primary buttons. JetBrains Mono for code, paths, identifiers and measurements.
- One primary (copper) button per surface. Everything else is secondary or quiet.
- Amber and red mean warning and error, always with an icon or words beside them.
- Density is a setting and changes row and control heights through `active_metrics`.

## Signature details

- The link chip: board, connection, port. The line between them shows the real state:
  none, port missing, present, or monitoring.
- Flash and RAM meters in the status bar, taken from the last build.
- The copper board drawing on the start screen.
- The pin map: the selected board with the names the code gives its pins.
- The memory map: your code in copper among the core and libraries in grey.

## Icons

Every icon is a drawn stroke in `icons.rs` on one grid. No emoji and no text glyphs in
buttons. Every icon-only control has a tooltip that names its shortcut, and an
accessible name.

## Interaction and states

- Use `components.rs` for buttons, fields, rows, tabs, combos and empty states. Use
  `components::virtual_rows` for any list that can grow.
- Use `dialogs::dialog` for dialogs: title and close button, body, right-aligned
  buttons with the primary action last. Escape cancels. A click outside does nothing,
  so typed text is never lost. Errors that belong to a dialog appear inside it.
- The first field of a dialog takes the focus and Enter submits.
- Background shortcuts are blocked while a dialog is open. Cancelling Preferences
  restores every previewed value.
- Every list has an empty state that says what to do next.
- Destructive or shared changes (removing a core, closing unsaved files) ask first.
- Work that starts before the window is usable (the first-run copy of the bundled
  toolchain) shows progress where its result appears, and offers a retry in the same
  place. Anything waiting on it says so, rather than failing as if a tool were missing.

## Copy

Sentence case, plain verbs, no exclamation marks. Numbers carry units. Say what happened
and what to do next.

## Checking a change

`gallery.rs` renders every screen, theme and dialog offscreen; the README has the
command. The same file drives the real app with keyboard and mouse events; add a test
there when you change how the editor, palette or menus respond.
