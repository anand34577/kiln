//! Wait for GDB and pass on what the sketch prints:
//! `cargo run -p kiln-sim --example simulate -- firmware.elf`

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("name a compiled program")?;
    let simulator = kiln_sim::Simulator::start(path.as_ref())?;
    println!("port {}", simulator.port);
    for bytes in &simulator.output {
        print!("{}", String::from_utf8_lossy(&bytes));
    }
    Ok(())
}
