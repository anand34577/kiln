//! Runs a real Arduino program, made with the official core, on the simulator.

use std::path::Path;

use kiln_sim::{load, Machine};

fn run_until(machine: &mut Machine, text: &str, milliseconds: u64) -> String {
    let limit = machine.cycles + milliseconds * 16_000;
    while machine.cycles < limit {
        machine.step().unwrap();
        if machine.sent.ends_with(text.as_bytes()) {
            break;
        }
    }
    String::from_utf8(std::mem::take(&mut machine.sent)).unwrap()
}

#[test]
fn a_sketch_keeps_time_prints_calculates_and_answers() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/board_check.elf");
    let mut machine = load(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(machine.chip.name, "atmega328p");
    let text = run_until(&mut machine, "i2c 2\r\n", 300);
    // `millis` moves in steps of 1.024 ms, so 49 and 50 are both right.
    let text = text.replace("waited 49", "waited 50");
    assert_eq!(
        text,
        "waited 50\r\nfloat 3.1429\r\nlong -97406784\r\ndivided -78935\r\neeprom 77\r\ni2c 2\r\n"
    );
    // Let setup finish.
    run_until(&mut machine, "never", 5);
    assert_eq!(machine.pin(13), (true, true));

    machine.analog[1] = 600;
    for _ in 0..3 {
        machine.drive(2, Some(false));
        run_until(&mut machine, "never", 1);
        machine.drive(2, None);
        run_until(&mut machine, "never", 1);
    }
    machine.receive(b"hello\n");
    assert_eq!(run_until(&mut machine, "\n", 100), "HELLO 600 3\r\n");
}
