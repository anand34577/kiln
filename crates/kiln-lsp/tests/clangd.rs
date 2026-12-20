//! The client with a real clangd, when there is one:
//! `KILN_CLANGD=/path/to/clangd cargo test -p kiln-lsp --test clangd -- --ignored`

use std::{path::PathBuf, sync::mpsc, time::Duration};

use kiln_lsp::{apply, Client, Event, Launch, Severity};

const CODE: &str = "// 😀\nint helper(int speed, int time) { return speed * time; }\nint main() {\n  int value = helper(1, 2);\n  return valu;\n}\n";

#[test]
#[ignore = "needs clangd"]
fn clangd_explains_completes_and_formats() {
    let program = PathBuf::from(std::env::var("KILN_CLANGD").unwrap());
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    // clangd dislikes Windows' verbatim paths.
    let root = PathBuf::from(root.to_str().unwrap().trim_start_matches(r"\\?\"));
    let file = root.join("main.cpp");
    std::fs::write(&file, CODE).unwrap();
    let (sender, events) = mpsc::channel();
    let client = Client::start(
        &Launch {
            program,
            args: vec!["--background-index=false".into()],
            root,
        },
        move |event| {
            let _ = sender.send(event);
        },
    )
    .unwrap();
    client.update(&file, CODE);
    let until = |wanted: &dyn Fn(&Event) -> bool| loop {
        let event = events.recv_timeout(Duration::from_secs(30)).unwrap();
        if wanted(&event) {
            return event;
        }
        assert_ne!(event, Event::Ended);
    };
    let event = until(&|event| matches!(event, Event::Diagnostics(_, found) if !found.is_empty()));
    let Event::Diagnostics(path, found) = event else {
        unreachable!()
    };
    assert_eq!(path, file);
    assert_eq!((found[0].line, found[0].column), (5, 10));
    assert_eq!(found[0].severity, Severity::Error);

    let id = client.complete(&file, 4, 18);
    let event = until(&|event| matches!(event, Event::Completion(..)));
    let Event::Completion(answered, items) = event else {
        unreachable!()
    };
    assert_eq!(answered, id);
    assert!(
        items
            .iter()
            .any(|item| item.label == "helper(int speed, int time)" && item.insert == "helper"),
        "{items:?}"
    );

    client.hover(&file, 4, 16);
    let event = until(&|event| matches!(event, Event::Hover(..)));
    assert!(matches!(&event, Event::Hover(_, Some(text)) if text.contains("helper")));

    client.definition(&file, 4, 16);
    let event = until(&|event| matches!(event, Event::Definition(..)));
    let Event::Definition(_, places) = event else {
        unreachable!()
    };
    assert_eq!((places[0].line, places[0].column), (2, 5));

    let untidy = CODE.replace("  int value = helper", "int   value=helper");
    client.update(&file, &untidy);
    client.format(&file, 2);
    let event = until(&|event| matches!(event, Event::Formatting(..)));
    let Event::Formatting(_, _, edits) = event else {
        unreachable!()
    };
    assert_eq!(apply(&untidy, &edits), CODE);
}
