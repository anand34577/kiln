# Plugins

A plugin adds commands to the command palette. Each command gets a piece of text and returns
a piece of text. It can do nothing else: it runs as WebAssembly in an interpreter that gives
it no files, network, processes, clock or hardware, at most 128 MB of memory and a limited
number of instructions. A module that asks for anything from outside is refused.

## Using one

1. Choose **Plugins** in the activity rail or command palette.
2. Open **Discover** to see the starter catalog. To use a community catalog, paste its HTTPS
   URL and choose **Load catalog**. **Install** fetches the two files for the selected plugin.
   **Add from a folder** is also available for local plugins.
3. In **Installed**, read what its commands get to see, then choose **Allow**.

The permission belongs to that exact version. If a file of the plugin changes, Kiln asks again.
An edit is shown as a diff and only applied when you say so; undo takes it back.

Catalog installation never replaces an existing plugin folder. A failed download, validation or
installation leaves the existing files and permissions unchanged. **Turn off** revokes permission
without deleting files; **Remove** revokes it only after the files are removed. Adding a local
folder is a separate operation and can replace an existing version; changed bytes need a new
**Allow** decision before they can run.

## Publishing a catalog

Publish the two plugin files at versioned HTTPS URLs, then publish a JSON index with this
shape. A GitHub Release or a static HTTPS site can host the files.

```json
{
  "schema": 1,
  "plugins": [
    {
      "id": "tidy",
      "name": "Tidy",
      "version": "1.0.0",
      "publisher": "Kiln contributors",
      "summary": "Trim trailing whitespace",
      "source": "https://example.org/tidy",
      "manifest": "https://example.org/tidy/v1.0.0/plugin.toml",
      "module": "https://example.org/tidy/v1.0.0/plugin.wasm",
      "digest": "replace with the computed SHA-256 hex digest"
    }
  ]
}
```

Calculate the digest from the files exactly as uploaded. The input is the manifest's byte
length as an unsigned 64-bit little-endian integer, followed by the manifest and WASM bytes.
For example, from the plugin folder:

```sh
python -c "from pathlib import Path; import hashlib; m = Path('plugin.toml').read_bytes(); w = Path('plugin.wasm').read_bytes(); print(hashlib.sha256(len(m).to_bytes(8, 'little') + m + w).hexdigest())"
```

Distribute the catalog URL so users can load it in **Discover**. Kiln checks the package
digest, manifest ID and version before installation. Each freshly downloaded plugin starts
disabled. The catalog's publisher field describes who listed the plugin, so provide a source
link that readers can review. To try a different catalog, load its URL in **Discover**.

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
