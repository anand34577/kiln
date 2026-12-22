use super::recovery::checksum;
use super::*;

fn invalid(s: &str) -> ToolError {
    ToolError::InvalidArguments(s.into())
}

impl ToolRegistry {
    pub(super) fn bench_profile(&self) -> Result<Value, ToolError> {
        let scope = checksum(self.project.root().as_os_str().as_encoded_bytes());
        let path = kiln_core::SettingsStore::platform_default()?
            .path()
            .with_file_name(format!("devices-{scope}.json"));
        let cfg: Value = if path.try_exists()? {
            if path.metadata()?.len() > 2_000_000 {
                return Err(invalid("Project profile is too large"));
            }
            serde_json::from_slice(&std::fs::read(path)?)?
        } else {
            json!({})
        };
        let target = self.lock_default_target()?.id.clone();
        let ports = available_ports()?;
        let resolved = cfg["selected"]
            .as_str()
            .and_then(|key| kiln_serial::identity::unique(&ports, key));
        Ok(
            json!({"target":target,"active":cfg["active"],"profiles":cfg["profiles"],
            "resolved_port":resolved.map(|p|&p.name),"wiring":cfg["wires"][&target],"checks":cfg["checks"],
            "pins":self.pins()?}),
        )
    }

    pub(super) async fn serial_suite(&self, args: &Map<String, Value>) -> Result<Value, ToolError> {
        let port = required_string(args, "port")?;
        let steps = args
            .get("expect")
            .and_then(Value::as_array)
            .filter(|a| (1..=32).contains(&a.len()))
            .and_then(|a| a.iter().map(Value::as_str).collect::<Option<Vec<_>>>())
            .ok_or_else(|| invalid("Provide 1 to 32 ordered serial expectations"))?;
        let ms = optional_u64(args, "duration_ms")?
            .unwrap_or(5000)
            .clamp(1, 30000);
        let capture = self
            .arbiter
            .service()
            .sequence(&port, Duration::from_millis(ms), 64000, &steps)
            .await?;
        Ok(
            json!({"success":capture.completed==steps.len(),"completed":capture.completed,"total":steps.len(),
            "next":steps.get(capture.completed),"reason":capture.reason,"port":port,
            "content":String::from_utf8_lossy(&capture.bytes)}),
        )
    }

    pub(super) fn esp_report(&self, args: &Map<String, Value>) -> Result<Value, ToolError> {
        let serial = optional_string(args, "serial")?.unwrap_or_default();
        if serial.len() > 65536 {
            return Err(invalid("Use at most 65536 serial bytes"));
        }
        let reset = serial
            .lines()
            .rev()
            .find(|l| l.contains("rst:") || l.contains("reset reason"));
        let path = optional_string(args, "path")?.unwrap_or_else(|| "partitions.csv".into());
        let file = self.project.resolve(&path)?;
        let parts = if file.try_exists()? {
            if !file.is_file() || file.metadata()?.len() > 65536 {
                return Err(invalid("Use a partition CSV under 64 KiB"));
            }
            partition_rows(&std::fs::read_to_string(file)?)?
        } else if args.contains_key("path") {
            return Err(invalid("Partition CSV not found"));
        } else {
            vec![]
        };
        let build = self.last_build();
        Ok(
            json!({"selected_target":self.lock_default_target()?.id,"reset":reset,
            "crash":kiln_insight::crash::crash(&serial,None),"partitions":parts,"source":path,
            "last_build_size":build.as_ref().map(|b|&b.size)}),
        )
    }
}

fn quantity(s: &str) -> Option<u64> {
    let text = s.trim().to_ascii_lowercase();
    let (v, f) = if let Some(n) = text.strip_suffix('k') {
        (n, 1024)
    } else if let Some(n) = text.strip_suffix('m') {
        (n, 1048576)
    } else {
        (text.as_str(), 1)
    };
    let n = if let Some(n) = v.strip_prefix("0x") {
        u64::from_str_radix(n, 16).ok()?
    } else {
        v.parse().ok()?
    };
    n.checked_mul(f)
}

fn partition_rows(csv: &str) -> Result<Vec<Value>, ToolError> {
    let mut rows = vec![];
    let mut ranges = vec![];
    for (index, line) in csv.lines().enumerate() {
        let line = line.split('#').next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        let fields: Vec<_> = line.split(',').map(str::trim).collect();
        let bad = || invalid(&format!("Invalid partition at line {}", index + 1));
        if fields.len() < 5 || fields[0].is_empty() || rows.len() >= 256 {
            return Err(bad());
        }
        let size = quantity(fields[4]).filter(|v| *v > 0).ok_or_else(bad)?;
        let start = if fields[3].is_empty() {
            None
        } else {
            Some(quantity(fields[3]).ok_or_else(bad)?)
        };
        if let Some(n) = start {
            let end = n.checked_add(size).ok_or_else(bad)?;
            if ranges.iter().any(|&(a, b)| n < b && end > a) {
                return Err(invalid(&format!(
                    "Overlapping partition at line {}",
                    index + 1
                )));
            }
            ranges.push((n, end));
        }
        rows.push(json!({"name":fields[0],"type":fields[1],"subtype":fields[2],"offset":start,"bytes":size}));
    }
    Ok(rows)
}

#[test]
fn csv_supports_units_preserves_auto_offsets_and_rejects_overlaps() {
    let rows = partition_rows("# Layout\napp,app,ota_0,0x10000,1M,\ndata,data,nvs,,16K").unwrap();
    assert_eq!(rows[0]["bytes"], 1048576);
    assert!(rows[1]["offset"].is_null());
    for bad in [
        "bad",
        "a,data,nvs,0,8K\nb,data,nvs,0x1000,1K",
        "a,data,nvs,0xffffffffffffffff,1",
        "a,data,nvs,0,0",
    ] {
        assert!(partition_rows(bad).is_err());
    }
}

impl ToolRegistry {
    pub(super) fn component_catalog(&self, args: &Map<String, Value>) -> Result<Value, ToolError> {
        use kiln_insight::templates::{components, EXAMPLES};
        let query = optional_string(args, "query")?
            .unwrap_or_default()
            .to_lowercase();
        let templates: Vec<_> = EXAMPLES
            .iter()
            .filter(|(n, d, _)| {
                n.to_lowercase().contains(&query) || d.to_lowercase().contains(&query)
            })
            .map(|(n, d, _)| json!({"name":n,"description":d}))
            .collect();
        let mut report =
            json!({"components":components(&query).collect::<Vec<_>>(),"templates":templates});
        if let Some(name) = optional_string(args, "template")? {
            let (_, _, source) = EXAMPLES
                .iter()
                .find(|e| e.0.eq_ignore_ascii_case(&name))
                .ok_or_else(|| invalid("Unknown template"))?;
            report["source"] = json!(source);
        }
        Ok(report)
    }

    pub(super) fn debug_context(&self, args: &Map<String, Value>) -> Result<Value, ToolError> {
        let serial = optional_string(args, "serial")?.unwrap_or_default();
        if serial.len() > 65536 {
            return Err(invalid("Use at most 65536 serial bytes"));
        }
        let report = self.pins()?;
        let last = self.last_build();
        // Do not guess which older ELF produced a supplied trace.
        let elf = last.as_ref().filter(|b| b.success).and_then(|b| {
            b.artifacts
                .iter()
                .find(|p| p.extension().is_some_and(|e| e == "elf"))
        });
        let crash = kiln_insight::crash::crash(&serial, elf.map(PathBuf::as_path));
        let build = last.as_ref().map(summarize_build);
        let next = if last.as_ref().is_some_and(|b| !b.success) {
            "Review the build diagnosis before testing hardware"
        } else if crash.is_some() {
            "Confirm the running firmware matches the ELF before trusting decoded frames"
        } else if !report.issues.is_empty() {
            "Review pin usage against the selected board"
        } else if last.is_none() {
            "Compile to collect evidence"
        } else {
            "Check the expected serial behavior"
        };
        Ok(
            json!({"selected_target":self.lock_default_target()?.id,"last_build":build,
            "pin_issues":report.issues,"serial_tail":log_excerpt(&serial,4096),"crash":crash,"next":next}),
        )
    }
}
