use super::*;
use kiln_build::{
    catalog,
    packages::{Catalog, Operation},
    run_capture, ArduinoBackend, CommandSpec,
};
type Args = Map<String, Value>;
type Reply = Result<Value, ToolError>;
fn invalid(s: &str) -> ToolError {
    ToolError::InvalidArguments(s.into())
}
impl ToolRegistry {
    fn arduino(&self) -> ArduinoBackend {
        ArduinoBackend::new(
            self.settings.arduino_cli.clone(),
            self.settings.additional_board_urls.clone(),
        )
    }
    pub(super) async fn board_catalog(&self, a: &Args) -> Reply {
        let q = optional_string(a, "query")?
            .unwrap_or_default()
            .to_lowercase();
        let found = self.arduino().targets(self.project.root()).await;
        let warning = found.as_ref().err().map(|e| e.to_string());
        let boards = found.unwrap_or_default();
        let offset = optional_u64(a, "offset")?.unwrap_or(0);
        let limit = optional_u64(a, "limit")?.unwrap_or(100).clamp(1, 100) as usize;
        let matches: Vec<_> = catalog::choices(&boards)
            .into_iter()
            .filter(|(t, _)| catalog::matches(t, &q))
            .collect();
        let total = matches.len();
        let start = offset.min(total as u64) as usize;
        let end = (start + limit).min(total);
        let rows:Vec<_>=matches[start..end].iter().map(|(t,ready)| {
            let core = t.id.rsplit_once(':').map(|(c,_)| c);
            json!({"name":t.name,"fqbn":t.id,"installed":ready,"core":core,"chip":catalog::esp_chip(&t.id)})
        }).collect();
        Ok(
            json!({"boards":rows,"warning":warning,"total":total,"next_offset":(end<total).then_some(end)}),
        )
    }
    pub(super) async fn board_options(&self, a: &Args) -> Reply {
        let id = optional_string(a, "fqbn")?
            .or_else(|| self.lock_default_target().ok()?.fqbn.clone())
            .ok_or_else(|| invalid("Specify an Arduino FQBN"))?;
        let r = run_capture(
            &CommandSpec::new(&self.settings.arduino_cli)
                .args(["board", "details", "--json", "--fqbn", &id]),
        )
        .await?;
        if !r.success {
            return Err(invalid(&r.output));
        }
        let data: Value = serde_json::from_str(&r.output)?;
        Ok(json!({"id":id,"options":data["config_options"]}))
    }
    pub(super) async fn examples(&self, a: &Args) -> Reply {
        let fqbn = self.lock_default_target()?.fqbn.clone();
        let list = self.arduino().examples(fqbn.as_deref()).await?;
        let q = optional_string(a, "query")?
            .unwrap_or_default()
            .to_lowercase();
        let selected = optional_string(a, "example")?;
        let mut names = vec![];
        for e in list {
            let name = format!("{}/{}", e.library, e.name);
            if selected.as_ref() == Some(&name) {
                let file = e.path.join(format!("{}.ino", e.name));
                let info = tokio::fs::symlink_metadata(&file).await?;
                if !info.is_file() || info.len() > MAX_FILE_BYTES {
                    return Err(invalid("Example is not a small sketch"));
                }
                return Ok(
                    json!({"name":name,"sketch":truncate(&tokio::fs::read_to_string(file).await?,MAX_LOG_CHARS)}),
                );
            }
            if name.to_lowercase().contains(&q) && names.len() < 150 {
                names.push(name);
            }
        }
        if selected.is_some() {
            return Err(invalid(
                "Example unavailable. List installed examples first.",
            ));
        }
        Ok(json!({"examples":names}))
    }
    pub(super) async fn library_search(&self, a: &Args) -> Reply {
        let q = optional_string(a, "query")?.unwrap_or_default();
        let op = if q.is_empty() {
            Operation::List
        } else {
            Operation::Search
        };
        let data = self.arduino().packages(Catalog::Libraries, op, &q).await?;
        Ok(json!({"output":truncate(&data,MAX_LOG_CHARS)}))
    }
    pub(super) async fn install_package(&self, a: &Args) -> Reply {
        let name = required_string(a, "name")?;
        let cli = self.arduino();
        let data = match required_string(a, "kind")?.as_str() {
            "core" => cli.install_core(&name).await?,
            "library" => {
                cli.packages(Catalog::Libraries, Operation::Install, &name)
                    .await?
            }
            _ => return Err(invalid("Choose library or core")),
        };
        Ok(json!({"installed":name,"output":truncate(&data,MAX_LOG_CHARS)}))
    }
    pub(super) async fn verify_matrix(&self, a: &Args) -> Reply {
        let ids = a
            .get("targets")
            .and_then(Value::as_array)
            .filter(|v| (1..=12).contains(&v.len()))
            .ok_or_else(|| invalid("Provide 1–12 targets"))?;
        let targets = ids
            .iter()
            .map(|id| id.as_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>()
            .filter(|ids| ids.iter().all(|id| !id.trim().is_empty()))
            .ok_or_else(|| invalid("Each target must be an FQBN or environment name"))?;
        let field = if self.project.kind() == ProjectKind::Arduino {
            "fqbn"
        } else {
            "environment"
        };
        let mut rows = vec![];
        for id in targets {
            let args = Map::from_iter([(field.to_string(), json!(id))]);
            let result = self.compile(&args).await;
            rows.push(match result {
                Ok(v) => {
                    let mut row = json!({"target":id,"success":v["success"],"size":v["size"],"diagnostics":v["diagnostics"],"duration_ms":v["duration_ms"]});
                    if v["success"] == false {
                        row["output"] = json!(log_excerpt(v["output"].as_str().unwrap_or_default(), 2048));
                    }
                    row
                }
                Err(e) => json!({"target":id,"success":false,"error":e.to_string()}),
            });
        }
        Ok(json!({"success": rows.iter().all(|row| row["success"] == true), "builds":rows}))
    }
    pub(super) async fn test_project(&self, a: &Args) -> Reply {
        let action = required_string(a, "action")?;
        if self.project.kind() != ProjectKind::PlatformIo {
            if action != "build" {
                return Err(invalid("Use build for a compile or syntax check. Use debug_avr for supported AVR firmware."));
            }
            return self.compile(a).await;
        }
        if !self.settings.platformio_allow_package_installs {
            return Err(invalid("Enable PlatformIO builds in Preferences first"));
        }
        let target = self.target_from_arguments(a).await?;
        self.save_open_editors()?;
        let mut cmd = CommandSpec::new(&self.settings.platformio)
            .cwd(self.project.root())
            .args(["test", "-e", &target.id]);
        let _lease;
        cmd = match action.as_str() {
            "list" => cmd.arg("--list-tests"),
            "build" => cmd.args(["--without-uploading", "--without-testing"]),
            "run" => {
                let port = required_string(a, "port")?;
                if port.trim().is_empty() || self.arbiter.service().session(&port).is_some() {
                    return Err(invalid(
                        "Provide a port and close its monitor before testing",
                    ));
                }
                let key = self.expected_device(&port, a)?;
                _lease = kiln_serial::identity::reserve(&port)?;
                kiln_serial::identity::confirm(&port, key.as_deref())?;
                cmd.args(["--upload-port", &port, "--test-port", &port])
            }
            _ => return Err(invalid("Choose list, build or run")),
        };
        if let Some(f) = optional_string(a, "filter")? {
            cmd = cmd.arg("--filter").arg(f);
        }
        let _guard = kiln_build::backend::project_lock(self.project.root())?;
        let r = tokio::time::timeout(Duration::from_secs(600), run_capture(&cmd))
            .await
            .map_err(|_| invalid("Test timed out"))??;
        Ok(
            json!({"success":r.success,"action":action,"environment":target.id,"output":log_excerpt(&r.output,MAX_LOG_CHARS)}),
        )
    }
    pub(super) async fn debug_avr(&self, a: &Args) -> Reply {
        let action = required_string(a, "action")?;
        let budget = optional_u64(a, "cycles")?
            .unwrap_or(16_000_000)
            .clamp(1, 64_000_000);
        let stop = optional_u64(a, "break_pc")?;
        let expect = optional_string(a, "expect")?.filter(|s| !s.is_empty());
        let input = optional_string(a, "input")?.unwrap_or_default();
        if input.len() > 4096 {
            return Err(invalid("UART input is limited to 4096 bytes"));
        }
        let analog = optional_u64(a, "analog0")?;
        if analog.is_some_and(|v| v > 1023) {
            return Err(invalid("analog0 must be 0 to 1023"));
        }
        let state = self.cpu.clone();
        let elf = if action == "start" {
            let build = self
                .last_build()
                .filter(|b| b.success)
                .ok_or_else(|| invalid("Compile the AVR project first"))?;
            Some(
                build
                    .artifacts
                    .into_iter()
                    .find(|p| p.extension().is_some_and(|x| x == "elf"))
                    .ok_or_else(|| invalid("No compiled ELF file"))?,
            )
        } else {
            None
        };
        tokio::task::spawn_blocking(move||{
 let mut slot=state.lock().map_err(|_|invalid("Simulator busy"))?;
 if action=="stop"{*slot=None;return Ok(json!({"stopped":true}));}
 if let Some(p)=elf{*slot=Some(kiln_sim::load(&std::fs::read(p)?).map_err(|e|invalid(&e.to_string()))?);}
 let cpu=slot.as_mut().ok_or_else(||invalid("Start the simulator first"))?;
 if let Some(v)=analog{cpu.analog[0]=v as u16;}
 cpu.receive(input.as_bytes());
 let mut reason=action.clone();
 let start=cpu.cycles;
 let mut last=0;
 match action.as_str(){
 "step"|"run"=>{
 reason="cycle limit".into();
 while cpu.cycles-start<budget{
 cpu.step().map_err(|e|invalid(&format!("Simulation stopped: {e:?}")))?;
 if action=="step"{reason="step".into();break;}
 if stop==Some(cpu.program_counter() as u64){reason="breakpoint".into();break;}
 if cpu.sent.len()!=last{
 last=cpu.sent.len();
 if expect.as_ref().is_some_and(|s|cpu.sent.ends_with(s.as_bytes())){reason="matched".into();break;}
 if last>=32768{reason="output limit".into();break;}
 }
 }
 }
 "inspect"|"start"=>{}
 _=>return Err(invalid("Unsupported simulator action"))
 }
 let pins:Vec<_>=(0..cpu.chip.pin_count()).filter_map(|n|{let (out,high)=cpu.pin(n);out.then(||json!({"pin":n,"high":high}))}).collect();
 let registers:Vec<_>=(0..32).map(|i|cpu.peek(i)).collect();
 let output=std::mem::take(&mut cpu.sent);
 Ok(json!({"success":expect.is_none() || reason=="matched","chip":cpu.chip.name,"pc":cpu.program_counter(),"stack":cpu.stack(),"cycles":cpu.cycles,"reason":reason,"matched":expect.map(|_|reason=="matched"),"serial":String::from_utf8_lossy(&output),"outputs":pins,"registers":registers}))
 }).await.map_err(|e|ToolError::Internal(e.to_string()))?
    }
}
