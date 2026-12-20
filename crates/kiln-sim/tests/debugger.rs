//! A real GDB debugging a real program on the simulator. It needs a toolchain,
//! so it runs only when asked for:
//! `KILN_DEBUG_PROGRAM=firmware.elf KILN_DEBUG_SOURCE=main.cpp cargo test -p kiln-sim --test debugger -- --ignored`

use std::{path::PathBuf, sync::mpsc, time::Duration};

use kiln_debug::{find_gdb, Breakpoint, Event, Launch, Reason, Session};
use kiln_sim::Simulator;

#[test]
#[ignore = "needs avr-gdb and a program built for debugging"]
fn a_sketch_is_stepped_through() {
    let program = PathBuf::from(std::env::var("KILN_DEBUG_PROGRAM").unwrap());
    let source = PathBuf::from(std::env::var("KILN_DEBUG_SOURCE").unwrap());
    let text = std::fs::read_to_string(&source).unwrap();
    let line_of = |part: &str| text.lines().position(|line| line.contains(part)).unwrap() + 1;
    let stop = |part: &str| Breakpoint {
        path: source.clone(),
        line: line_of(part),
    };
    let simulator = Simulator::start(&program).unwrap();
    simulator.board.lock().unwrap().analog[0] = 600;
    let (sender, events) = mpsc::channel();
    let sender = std::sync::Mutex::new(sender);
    let session = Session::start(
        Launch {
            gdb: find_gdb(&program).unwrap(),
            program,
            address: format!("127.0.0.1:{}", simulator.port),
            program_target: false,
            breakpoints: [stop("history[level % 256]++")].into(),
        },
        move |event| {
            let _ = sender.lock().unwrap().send(event);
        },
    )
    .unwrap();
    let until = |wanted: &dyn Fn(&Event) -> bool| loop {
        let event = events.recv_timeout(Duration::from_secs(20)).unwrap();
        if wanted(&event) {
            break event;
        }
        assert!(
            !matches!(event, Event::Failed(_) | Event::Ended),
            "{event:?}"
        );
    };
    let stopped = |reason: Reason| move |event: &Event| *event == Event::Stopped(reason.clone());

    until(&|event| matches!(event, Event::Placed(_, Ok(_))));
    // The registers are the last thing read about a stop.
    until(&|event| matches!(event, Event::Registers(_)));
    session.watch(vec!["level * 2".into(), "missing".into()]);
    session.resume();
    until(&stopped(Reason::Breakpoint));
    let Event::Stack(stack) = until(&|event| matches!(event, Event::Stack(_))) else {
        unreachable!()
    };
    assert!(stack[0].function.starts_with("loop"));
    assert_eq!(stack[0].line, Some(line_of("history[level % 256]++")));
    assert_eq!(
        stack[0].path.as_ref().unwrap().file_name(),
        source.file_name()
    );
    let Event::Variables(variables) = until(&|event| matches!(event, Event::Variables(_))) else {
        unreachable!()
    };
    assert!(variables
        .iter()
        .any(|v| v.name == "level" && v.value == "600"));
    until(&|event| *event == Event::Evaluated("level * 2".into(), Ok("1200".into())));
    until(&|event| matches!(event, Event::Evaluated(_, Err(_))));

    session.step_over();
    until(&stopped(Reason::Step));
    session.step_into();
    until(&stopped(Reason::Step));
    let Event::Stack(stack) = until(&|event| matches!(event, Event::Stack(_))) else {
        unreachable!()
    };
    assert!(stack[0].function.starts_with("Motor::run"), "{stack:?}");
    session.run_back_to(1);
    until(&stopped(Reason::Step));
    until(&|event| matches!(event, Event::Registers(_)));

    // Change breakpoints while it runs, without a visible stop.
    session.set_breakpoints(Default::default());
    session.resume();
    until(&|event| *event == Event::Running);
    std::thread::sleep(Duration::from_millis(300));
    let printing = stop("Serial.println(level)");
    session.set_breakpoints([printing.clone()].into());
    until(&|event| matches!(event, Event::Placed(placed, Ok(_)) if *placed == printing));
    until(&stopped(Reason::Breakpoint));
    until(&|event| matches!(event, Event::Registers(_)));
    session.set_breakpoints(Default::default());
    session.resume();
    until(&|event| *event == Event::Running);
    std::thread::sleep(Duration::from_millis(300));
    session.pause();
    until(&stopped(Reason::Paused));
    until(&|event| matches!(event, Event::Registers(_)));
    let printed: Vec<u8> = simulator.output.try_iter().flatten().collect();
    assert!(String::from_utf8(printed).unwrap().contains("600\r\n"));

    let beginning = stop("Serial.begin");
    session.set_breakpoints([beginning].into());
    session.restart();
    until(&stopped(Reason::Breakpoint));
    let Event::Stack(stack) = until(&|event| matches!(event, Event::Stack(_))) else {
        unreachable!()
    };
    assert!(stack[0].function.starts_with("setup"), "{stack:?}");
}
