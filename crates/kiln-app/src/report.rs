//! Insight for the command line, as text for people or JSON for scripts.

use std::io::Read;

use anyhow::{anyhow, Result};
use kiln_insight::{explain::explain as explain_line, memory::Area, pins::Level};
use kiln_mcp::Health;
use serde::Serialize;

use crate::{make_registry, ReportArgs};

fn json(value: &impl Serialize) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

pub(crate) async fn doctor(arguments: ReportArgs) -> Result<()> {
    let checks = make_registry(&arguments.project, &arguments.target, Vec::new())?
        .doctor()
        .await?;
    if arguments.json {
        json(&checks)?;
    } else {
        for check in &checks {
            let mark = match check.health {
                Health::Good => "ok     ",
                Health::Attention => "check  ",
                Health::Problem => "problem",
            };
            println!("{mark}  {:<12} {}", check.name, check.detail.trim());
            if let Some(fix) = &check.fix {
                println!("{:>22} {fix}", "→");
            }
        }
    }
    if checks.iter().any(|check| check.health == Health::Problem) {
        return Err(anyhow!("The project is not ready to build."));
    }
    Ok(())
}

pub(crate) fn pins(arguments: ReportArgs) -> Result<()> {
    let report = make_registry(&arguments.project, &arguments.target, Vec::new())?.pins()?;
    if arguments.json {
        return json(&report);
    }
    println!("{}", report.board.unwrap_or("Unknown board"));
    for pin in &report.pins {
        let name = pin.name.as_deref().unwrap_or("");
        println!("  {:<8} {:<18} {}", pin.label, name, pin.modes.join(", "));
    }
    for site in &report.unresolved {
        println!(
            "  ?        {:<18} {}:{}, decided while the sketch runs",
            site.pin, site.path, site.line
        );
    }
    for issue in &report.issues {
        let level = match issue.level {
            Level::Error => "error",
            Level::Warning => "warning",
            Level::Note => "note",
        };
        println!("{level}: {}:{}: {}", issue.path, issue.line, issue.message);
    }
    Ok(())
}

pub(crate) fn memory(arguments: ReportArgs) -> Result<()> {
    let map = make_registry(&arguments.project, &arguments.target, Vec::new())?.memory()?;
    if arguments.json {
        return json(&map);
    }
    for (title, area) in [
        ("Flash", Area::Flash),
        ("RAM", Area::Ram),
        ("Code RAM", Area::CodeRam),
    ] {
        if map.total(area) == 0 {
            continue;
        }
        println!("{title}: {} bytes", map.total(area));
        for item in map.in_area(area).take(15) {
            println!("  {:>7}  {}", item.size, item.name);
        }
    }
    Ok(())
}

pub(crate) fn explain(arguments: ReportArgs) -> Result<()> {
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text)?;
    // Outside a project the meaning is still known, only not the names.
    let crash = match make_registry(&arguments.project, &arguments.target, Vec::new()) {
        Ok(registry) => registry.crash(&text)?,
        Err(_) => kiln_insight::crash::crash(&text, None),
    };
    let lines: Vec<_> = text
        .lines()
        .filter_map(|line| Some((line.trim(), explain_line(line)?)))
        .collect();
    if arguments.json {
        return json(&serde_json::json!({ "crash": crash, "messages": lines }));
    }
    if crash.is_none() && lines.is_empty() {
        println!("Nothing here has a known explanation.");
    }
    if let Some(crash) = crash {
        println!("{}\n{}", crash.reason, crash.meaning);
        for frame in &crash.frames {
            let function = frame.function.as_deref().unwrap_or("?");
            let place = match (&frame.path, frame.line) {
                (Some(path), Some(line)) => format!("{path}:{line}"),
                _ => String::new(),
            };
            println!("  0x{:08x}  {function}  {place}", frame.address);
        }
        if let Some(reason) = crash.unresolved {
            println!("{reason}");
        }
    }
    for (line, explanation) in lines {
        println!("{line}\n  {}\n  {}", explanation.cause, explanation.fix);
    }
    Ok(())
}
