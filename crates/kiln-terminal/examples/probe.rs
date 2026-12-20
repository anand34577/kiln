use std::time::Duration;

fn main() {
    let dir = std::env::current_dir().unwrap();
    let terminal = kiln_terminal::Terminal::start(None, &dir, 80, 24).unwrap();
    for step in 0..6 {
        std::thread::sleep(Duration::from_millis(1000));
        println!("--- t={step}s ---");
        terminal.read(|screen| {
            println!(
                "size={:?} cursor={:?}",
                screen.size(),
                screen.cursor_position()
            );
            println!("{}", screen.contents());
        });
        if step == 2 {
            terminal.write(b"echo KILN_PROBE\r").unwrap();
        }
    }
    terminal.kill();
}
