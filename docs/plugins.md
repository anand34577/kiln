# Plugins

A plugin adds commands to the command palette. Each command gets a piece of text and returns
a piece of text. It can do nothing else: it runs as WebAssembly in an interpreter that gives
it no files, network, processes, clock or hardware, at most 128 MB of memory and a limited
number of instructions. A module that asks for anything from outside is refused.

## Using one

1. Open the command palette (Ctrl+K) and choose **Plugins**.
2. **Add from a folder** copies the plugin next to Kiln's settings. It is off.
3. Read what its commands get to see, then choose **Allow**.

The permission belongs to that exact version. If a file of the plugin changes, Kiln asks again.
An edit is shown as a diff and only applied when you say so; undo takes it back.

## Writing one

A plugin is a folder with two files. `plugin.toml` describes it:

```toml
id = "tidy"
name = "Tidy"
version = "1.0.0"
description = "Removes spaces at the end of lines."
module = "plugin.wasm"

[[commands]]
id = "trim"                              # the exported function
title = "Remove spaces at line ends"
reads = "file"                           # nothing, file, build_output or serial
gives = "edit"                           # text, or edit (needs reads = "file")
```

`plugin.wasm` exports:

| Export | Type | Meaning |
| --- | --- | --- |
| `memory` | memory | Where texts are exchanged |
| `kiln_alloc` | `(i32) -> i32` | Returns the address of that many free bytes |
| each command | `(i32, i32) -> i64` | Gets address and length of the input; returns `address << 32 \| length` of the answer |

Texts are UTF-8 with `\n` line endings. Every call starts with fresh memory, so nothing has to
be freed and nothing is remembered.

[examples/plugins/tidy](../examples/plugins/tidy) is a complete plugin in WebAssembly text
format. After changing it, build it with:

```bash
cargo run -p kiln-plugin --example assemble -- examples/plugins/tidy
```

Any language that compiles to a WebAssembly module without imports should work. Only the text
format example was tested.

## Limits

Plugins cannot add panels, run in the background, react to events or call other tools. That is
deliberate for now: each of those needs its own permission that people can understand.
