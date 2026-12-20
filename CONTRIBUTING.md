# Working on Kiln

Kiln is a Rust workspace: fourteen crates and one desktop binary. This file covers
what you need to build it, how the code is laid out, and what a change has to pass
before it can land.

## What you need

- Rust 1.95 or newer (the workspace declares `rust-version = "1.95"`, edition
  2021). `rustup` is the easy way.
- Windows, Linux or macOS. Linux also needs `libudev-dev`, `libwayland-dev`,
  `libxkbcommon-dev`, `libxcb1-dev`, `libgtk-3-dev` and `pkg-config`, as CI does.
- Python 3.10 or newer for `tools/`, which holds the documentation generator, the
  release assembly and their tests.
- Optional, and only for the features that use them: `arduino-cli` with a core
  installed, `platformio`, `clangd`, `avr-gdb`, `git`.

The bundled kit is optional too. With `starter/` next to the executable, Kiln
compiles offline and copies that folder out on first run. Without it, Kiln uses
whatever `arduino-cli` is on `PATH`.

## Build and run

```bash
cargo build -p kiln-app            # debug binary at target/debug/kiln
cargo run -p kiln-app -- --help    # the command line: build, doctor, pins, memory, mcp
cargo build --release --locked -p kiln-app
```

Open a project from the window, or pass one:

```bash
cargo run -p kiln-app -- path/to/MySketch
```

## What has to pass

Run these before you push. CI runs the same commands on Windows, Linux and macOS.

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
python -B tools/docs.py --check
python -B -m unittest discover -s tools -p 'test_docs.py'
python -B -m unittest discover -s tools -p 'test_release.py'
```

`cargo test --workspace` runs the gallery tests too. They drive the real window
offscreen, which is why they are slower than the unit tests. A handful of tests
are `#[ignore]`d because they need a toolchain, a board or `avr-gdb`; the ignore
message says which. `cargo test -- --ignored` runs them.

If `actionlint` is in `target/`, use it on the workflows:

```bash
./target/actionlint.exe .github/workflows/ci.yml .github/workflows/release.yml .github/workflows/docs.yml
```

## Layout

| Crate | What lives there |
| --- | --- |
| `kiln-core` | Settings, sessions, projects as a type, finding tools, the bundled kit |
| `kiln-project` | Arduino and PlatformIO projects on disk |
| `kiln-build` | Build backends, the board catalog, package installs, diagnostics |
| `kiln-insight` | Memory maps, pin usage, disassembly, crash decoding, plain-English explanations |
| `kiln-debug` | The GDB session: breakpoints, stack, variables, events |
| `kiln-sim` | The AVR machine, its chips, peripherals and the GDB server |
| `kiln-serial` | Ports, the monitor, the plotter's data |
| `kiln-terminal` | The embedded terminal |
| `kiln-lsp` | `clangd` as a child process |
| `kiln-git` | Status, diffs, staging, commits |
| `kiln-plugin` | The plugin host and its sandboxing |
| `kiln-agent` | Providers, prompts, the tool layer an assistant calls |
| `kiln-mcp` | The same tools over MCP, plus the registry that holds project state |
| `kiln-app` | The window: views, panels, editor, debugger UI, the `kiln` binary |

`docs/ARCHITECTURE.md` explains how they fit together, and
`docs/TECHNICAL_DECISIONS.md` records why the awkward choices are the way they
are. Read those two before a large change.

## Style

- Match what is already in the file. The codebase uses short doc comments on
  public items, `anyhow` at the edges and typed errors inside, and no `unwrap` on
  anything a user can trigger.
- Comments say what the code does or why it is odd. They do not narrate the edit.
- The UI keeps its own vocabulary in `theme.rs` and `components.rs`: use those
  helpers rather than raw `egui` calls, so light, dark and high-contrast themes
  stay consistent.
- New user-visible text is written for someone who has never seen the project. No
  filler, no exclamation marks, no emoji.

## Tests

- Unit tests sit beside the code in a `#[cfg(test)] mod tests`.
- Anything that needs a project on disk uses `tempfile`.
- The window is tested through `crates/kiln-app/src/gallery.rs`, which builds a
  real app offscreen, clicks it, types into it and can save PNGs when
  `KILN_GALLERY` points at a folder. Add a test there for a change you cannot
  reach from a unit test.
- Never let a test depend on the network, a real board, or the user's own
  settings. If it needs a tool, mark it `#[ignore]` and say what it needs.

## Documentation

- `README.md` is the front door; `docs/` holds the longer guides.
- `docs/wiki/` is the source of the GitHub wiki. One `.md` per page, plus
  `Home.md` and `_Sidebar.md`.
- The site under `target/docs/` is generated; never edit it.
- `docs/mcp.md` documents the MCP tools, and a test fails when its table and the
  registry disagree.

If you change how something is set up, how a command is spelled, or what a
feature does, update the README, the affected wiki page and `CHANGELOG.md` in the
same change.

## Commits and pull requests

- One change per branch, named for the change: `feature/offline-sync`,
  `bugfix/crash-on-empty-scan`, `docs/wiki-refresh`.
- Commit subject in the imperative, under 72 characters, no trailing period. The
  body explains what a user will notice and anything a reviewer should know.
- A pull request states what changed, why, and how it was tested. If something was
  not tested, say so; that is more useful than a green claim.
- Do not commit build output, `target/`, `.kiln/`, editor folders or secrets. The
  `.gitignore` covers the first three.

## Security

`SECURITY.md` says how to report a problem privately. Do not open a public issue
for one.
