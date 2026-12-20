//! Turn a plugin in WebAssembly text format into the module Kiln loads:
//! `cargo run -p kiln-plugin --example assemble -- examples/plugins/tidy`

use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let folder = PathBuf::from(std::env::args().nth(1).ok_or("name the plugin's folder")?);
    let module = wat::parse_file(folder.join("plugin.wat"))?;
    std::fs::write(folder.join("plugin.wasm"), module)?;
    let plugin = kiln_plugin::Plugin::load(&folder)?;
    println!("{} {}", plugin.manifest.name, plugin.digest);
    Ok(())
}
