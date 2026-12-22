//! Restore an explicitly reviewed release without rebuilding it.
use super::*;
use kiln_build::UploadRequest;
use sha2::{Digest, Sha256};

pub(crate) fn checksum(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn invalid(message: &str) -> ToolError {
    ToolError::InvalidArguments(message.into())
}

fn bounded(path: &Path, limit: u64) -> Result<Vec<u8>, ToolError> {
    use std::io::Read;
    if !path.is_file() || path.is_symlink() {
        return Err(invalid("Expected a regular release file"));
    }
    let mut data = Vec::new();
    std::fs::File::open(path)?
        .take(limit + 1)
        .read_to_end(&mut data)?;
    if data.is_empty() || data.len() as u64 > limit {
        return Err(invalid("Empty or oversized release file"));
    }
    Ok(data)
}

// Strict subset of https://github.com/microsoft/uf2 for offline inspection.
// Reject file containers, extension blocks and concatenated family images.
fn uf2_info(data: &[u8]) -> Result<Value, ToolError> {
    let fail = || invalid("Expected a complete single-family UF2 with standard flash blocks");
    if data.is_empty() || !data.len().is_multiple_of(512) {
        return Err(fail());
    }
    let count = data.len() / 512;
    let mut seen = vec![false; count];
    let mut ranges = Vec::with_capacity(count);
    let mut family = None;
    for block in data.as_chunks::<512>().0 {
        let word = |i: usize| u32::from_le_bytes(block[i..i + 4].try_into().unwrap());
        let id = word(28);
        let index = word(20) as usize;
        let size = word(16);
        if word(0) != 0x0a324655
            || word(4) != 0x9e5d5157
            || word(508) != 0x0ab16f30
            || word(8) != 0x2000
            || id == 0
            || family.is_some_and(|prev| prev != id)
            || word(24) as usize != count
            || index >= count
            || seen[index]
            || !(1..=476).contains(&size)
        {
            return Err(fail());
        }
        family = Some(id);
        seen[index] = true;
        ranges.push((word(12), word(12).checked_add(size).ok_or_else(fail)?));
    }
    ranges.sort_unstable();
    if ranges.windows(2).any(|r| r[0].1 > r[1].0) {
        return Err(fail());
    }
    let pico = family == Some(0xe48bff56)
        && count <= 8192
        && ranges
            .iter()
            .enumerate()
            .all(|(i, &(start, end))| start == 0x10000000 + 256 * i as u32 && end - start == 256);
    Ok(json!({"family":format!("0x{:08X}",family.unwrap()),"blocks":count,"pico_layout":pico}))
}

fn keygen() -> std::path::PathBuf {
    #[cfg(windows)]
    {
        std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_default())
            .join("System32/OpenSSH/ssh-keygen.exe")
    }
    #[cfg(not(windows))]
    {
        "/usr/bin/ssh-keygen".into()
    }
}

// Pin the verifier, signer policy and namespace outside untrusted archives.
// Verify the exact bytes we parse, including line endings.
fn verify_signature(manifest: &[u8], signature: &[u8], signers: &Path) -> Result<(), ToolError> {
    use std::process::{Command, Stdio};
    let temp = tempfile::tempdir()?;
    let sig = temp.path().join("manifest.sig");
    let raw = temp.path().join("manifest");
    std::fs::write(&sig, signature)?;
    std::fs::write(&raw, manifest)?;
    let mut check = Command::new(keygen());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        check.creation_flags(0x08000000);
    }
    let result = check
        .current_dir(temp.path())
        .args([
            "-Y",
            "verify",
            "-I",
            "firmware",
            "-n",
            "kiln-firmware",
            "-f",
        ])
        .arg(signers)
        .arg("-s")
        .arg(sig)
        .stdin(Stdio::from(std::fs::File::open(raw)?))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if !result.success() {
        return Err(invalid("Release signature rejected. Check the trusted signer, namespace and exact manifest bytes."));
    }
    Ok(())
}

struct Release {
    recipe: Option<kiln_build::platformio::RecoveryRecipe>,
    report: Value,
    images: Vec<(String, Vec<u8>)>,
}

impl ToolRegistry {
    fn release(&self, args: &Map<String, Value>) -> Result<Release, ToolError> {
        let folder = required_path(args, "path")?;
        let raw = bounded(&self.project.resolve(folder.join("manifest.json"))?, 65536)?;
        let verified = if let Some(file) = std::env::var_os("KILN_FIRMWARE_SIGNERS") {
            let signers = PathBuf::from(file);
            if !signers.is_absolute()
                || std::fs::canonicalize(&signers)?
                    .starts_with(std::fs::canonicalize(self.project.root())?)
            {
                return Err(invalid(
                    "Use an absolute firmware signers file outside the project",
                ));
            }
            let signature = bounded(
                &self.project.resolve(folder.join("manifest.json.sig"))?,
                16384,
            )?;
            verify_signature(&raw, &signature, &signers)?;
            true
        } else {
            false
        };
        let manifest: Value = serde_json::from_slice(&raw)?;
        let target = manifest["target"]
            .as_str()
            .ok_or_else(|| invalid("Missing release board"))?;
        if self.project.kind() == ProjectKind::MicroPython {
            return Err(invalid("Use micropython_plan for Python deployments"));
        }
        let uf2_name = if self.project.kind() == ProjectKind::PlatformIo {
            "firmware.uf2".to_owned()
        } else {
            format!("{}.ino.uf2", self.project.name())
        };
        if let Some(expected) = manifest["sha256"].get(&uf2_name) {
            let data = bounded(
                &self.project.resolve(folder.join(&uf2_name))?,
                64 * 1024 * 1024,
            )?;
            let hash = checksum(&data);
            if *expected != hash {
                return Err(invalid("UF2 checksum mismatch"));
            }
            let uf2 = uf2_info(&data)?;
            let bytes = data.len();
            return Ok(Release {
                recipe: None,
                images: vec![(uf2_name.clone(), data)],
                report: json!({"signature_verified":verified,"target":target,"version":manifest["version"],"uf2":uf2,"files":{(uf2_name):hash},"sha256":hash,"bytes":bytes,"inspection_only":true}),
            });
        }
        let recipe = if self.project.kind() == ProjectKind::PlatformIo {
            let recipe = kiln_build::platformio::RecoveryRecipe::read(self.project.root(), target)?;
            if serde_json::to_value(&recipe)? != manifest["platformio"] {
                return Err(invalid("Missing or mismatched PlatformIO configuration. Restore the original platformio.ini or archive a new build."));
            }
            Some(recipe)
        } else {
            None
        };
        let suffixes: &[&str] =
            if let Some(recipe) = &recipe {
                recipe.images()
            } else {
                match target.split(':').take(3).collect::<Vec<_>>().as_slice() {
                    ["arduino", "avr", board] if !board.is_empty() => &["hex"],
                    ["esp32", "esp32", "esp32" | "esp32c3" | "esp32s3"]
                        if !target.to_lowercase().contains("eraseflash=all") =>
                    {
                        &["bootloader.bin", "partitions.bin", "bin"]
                    }
                    _ => return Err(invalid(
                        "Use an Arduino AVR or standard ESP32, C3 or S3 release without full erase",
                    )),
                }
            };
        let mut images = Vec::new();
        let mut hashes = std::collections::BTreeMap::new();
        let mut bytes = 0;
        for suffix in suffixes {
            let file = if recipe.is_some() {
                suffix.to_string()
            } else {
                format!("{}.ino.{suffix}", self.project.name())
            };
            let data = bounded(
                &self.project.resolve(folder.join(&file))?,
                if *suffix == "bin" {
                    32 * 1024 * 1024
                } else {
                    2_000_000
                },
            )?;
            let digest = checksum(&data);
            if manifest["sha256"][&file] != digest {
                return Err(invalid("Release checksum mismatch. Use an intact archive."));
            }
            if let Some(r) = &recipe {
                r.validate_image(&file, &data)?;
            }
            hashes.insert(file.clone(), digest);
            bytes += data.len();
            images.push((file, data));
        }
        // One review token covers every required image, with a stable filename order.
        let digest = if let Some(r) = &recipe {
            checksum(&serde_json::to_vec(&(r, &hashes))?)
        } else if images.len() == 1 {
            checksum(&images[0].1)
        } else {
            checksum(&serde_json::to_vec(&hashes)?)
        };
        Ok(Release {
            report: json!({"signature_verified":verified,"platformio":recipe,"target":target,"version":manifest["version"],"files":hashes,"sha256":digest,"bytes":bytes}),
            images,
            recipe,
        })
    }

    /// Desktop picker only. The MCP server never receives a host drive path.
    pub async fn copy_pico(
        &self,
        folder: &str,
        reviewed: &str,
        drive: &Path,
    ) -> Result<Value, ToolError> {
        use std::io::Write;
        let _guard = self.build_lock.lock().await;
        let _lock = kiln_build::backend::project_lock(self.project.root())?;
        let args = json!({"path":folder});
        let release = self.release(args.as_object().unwrap())?;
        const PICO: &str = "rp2040:rp2040:rpipico";
        if self.project.kind() != ProjectKind::Arduino
            || release.report["target"] != PICO
            || self.lock_default_target()?.id != PICO
            || release.report["uf2"]["pico_layout"] != true
            || kiln_build::arduino::locked_board(self.project.root()).is_some_and(|b| b != PICO)
            || release.report["sha256"] != reviewed
        {
            return Err(invalid(
                "Recheck the Pico board, 2 MB layout and release digest",
            ));
        }
        if !drive.is_absolute() || drive.is_symlink() || !drive.is_dir() {
            return Err(invalid("Select the root of the Pico BOOTSEL drive"));
        }
        let drive = std::fs::canonicalize(drive)?;
        let _lease = kiln_serial::identity::reserve(&drive.to_string_lossy())?;
        let info = bounded(&drive.join("INFO_UF2.TXT"), 4096)?;
        let text =
            std::str::from_utf8(&info).map_err(|_| invalid("Invalid BOOTSEL information"))?;
        if !text.lines().any(|l| l.trim() == "Board-ID: RPI-RP2")
            || !text.lines().any(|l| l.trim() == "Model: Raspberry Pi RP2")
        {
            return Err(invalid("Expected a Pico in RP2040 BOOTSEL mode"));
        }
        let mut output = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(drive.join("KILN.UF2"))?;
        output.write_all(&release.images[0].1)?;
        output.sync_all()?;
        Ok(
            json!({"success":true,"sha256":reviewed,"readback":false,"bytes":release.images[0].1.len()}),
        )
    }

    pub(super) fn inspect_release(&self, args: &Map<String, Value>) -> Result<Value, ToolError> {
        Ok(self.release(args)?.report)
    }

    pub(super) async fn restore_release(
        &self,
        args: &Map<String, Value>,
    ) -> Result<Value, ToolError> {
        let _guard = self.build_lock.lock().await;
        let Release {
            report,
            images,
            recipe,
        } = self.release(args)?;
        if report["inspection_only"] == true {
            return Err(invalid("UF2 supports offline inspection only"));
        }
        let pio = recipe.is_some();
        if args.contains_key(if pio { "fqbn" } else { "environment" }) {
            return Err(invalid("Specify only the release target"));
        }
        let board = required_string(args, if pio { "environment" } else { "fqbn" })?;
        let port = required_string(args, "port")?;
        let key = required_string(args, "usb_id")?;
        if (!pio && self.project.kind() != ProjectKind::Arduino)
            || report["target"] != board
            || self.lock_default_target()?.id != board
            || (!pio
                && kiln_build::arduino::locked_board(self.project.root())
                    .is_some_and(|id| id != board))
        {
            return Err(invalid(
                "Select the exact release target and check sketch.yaml before recovery",
            ));
        }
        if report["sha256"] != required_string(args, "sha256")? {
            return Err(invalid("The reviewed image changed. Inspect it again."));
        }
        kiln_serial::identity::confirm(&port, Some(&key))?;
        let staged = tempfile::tempdir()?;
        for (name, data) in images {
            std::fs::write(staged.path().join(name), data)?;
        }
        let backend = self.backend()?;
        let mut request = UploadRequest::from_build(&BuildRequest::new(
            self.project.root().into(),
            if pio {
                Target::platformio(&board)
            } else {
                Target::arduino(&board, &board)
            },
        ));
        request.build_dir = staged.path().into();
        request.port = Some(port.clone());
        request.usb_id = Some(key.clone());
        request.verify = !pio;
        request.recipe = recipe;
        let paused = self.arbiter.pause(&port);
        let result = backend
            .upload(request, self.jobs.start(JobKind::Upload))
            .await;
        let monitor = paused
            .and_then(|p| self.arbiter.resume_checked(&p, Some(&key)).err())
            .map(|e| e.to_string());
        let result = result?;
        Ok(
            json!({"success":result.success,"release":report,"port":port,"monitor_error":monitor,
            "output":log_excerpt(&result.output,MAX_LOG_CHARS)}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires OpenSSH with SSH signature support"]
    fn signed_manifest_binds_bytes_and_identity() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let ssh = |args: &[&str]| {
            assert!(std::process::Command::new(keygen())
                .current_dir(root)
                .args(args)
                .status()
                .unwrap()
                .success());
        };
        ssh(&["-q", "-t", "ed25519", "-N", "", "-f", "test"]);
        let signers = root.join("signers");
        let public = std::fs::read_to_string(root.join("test.pub")).unwrap();
        std::fs::write(&signers, format!("firmware {public}")).unwrap();
        std::fs::write(root.join("manifest.json"), b"reviewed").unwrap();
        ssh(&[
            "-Y",
            "sign",
            "-f",
            "test",
            "-n",
            "kiln-firmware",
            "manifest.json",
        ]);
        let sig = std::fs::read(root.join("manifest.json.sig")).unwrap();
        verify_signature(b"reviewed", &sig, &signers).unwrap();
        assert!(verify_signature(b"changed", &sig, &signers).is_err());
        std::fs::write(&signers, format!("unknown {public}")).unwrap();
        assert!(verify_signature(b"reviewed", &sig, &signers).is_err());
    }

    #[tokio::test]
    async fn only_the_reviewed_release_and_selected_target_can_be_restored() {
        let tmp = tempfile::tempdir().unwrap();
        let p = Project::create_arduino(tmp.path(), "Blink").unwrap();
        let dir = p.root().join("firmware-1.0.0");
        std::fs::create_dir(&dir).unwrap();
        let digest = checksum(b"image");
        std::fs::write(dir.join("Blink.ino.hex"), b"image").unwrap();
        std::fs::write(
            dir.join("manifest.json"),
            json!({"target":"arduino:avr:uno","sha256":{"Blink.ino.hex":digest}}).to_string(),
        )
        .unwrap();
        let r = super::super::tests::registry(p, ApprovalPolicy::default());
        let mut args = json!({"path":"firmware-1.0.0","fqbn":"arduino:avr:nano","sha256":digest,"port":"test","usb_id":"missing"});
        assert_eq!(
            r.call("inspect_release", json!({"path":"firmware-1.0.0"}))
                .await
                .unwrap()["sha256"],
            digest
        );
        assert!(matches!(
            r.call("restore_release", args.clone()).await,
            Err(ToolError::ApprovalRequired(_))
        ));
        assert!(r
            .call_approved("restore_release", args.clone())
            .await
            .unwrap_err()
            .to_string()
            .contains("target"));
        args["fqbn"] = json!("arduino:avr:uno");
        args["sha256"] = json!("changed");
        assert!(r.call_approved("restore_release", args).await.is_err());
        std::fs::write(dir.join("Blink.ino.hex"), b"changed").unwrap();
        assert!(r
            .call("inspect_release", json!({"path":"firmware-1.0.0"}))
            .await
            .is_err());
        assert!(r
            .call("inspect_release", json!({"path":"../escape"}))
            .await
            .is_err());
    }

    #[tokio::test]
    async fn esp_recovery_checks_all_images_and_refuses_erase() {
        let tmp = tempfile::tempdir().unwrap();
        let p = Project::create_arduino(tmp.path(), "Sensor").unwrap();
        let dir = p.root().join("firmware-1.0.0");
        std::fs::create_dir(&dir).unwrap();
        let mut hashes = json!({});
        for suffix in ["bin", "bootloader.bin", "partitions.bin"] {
            let file = format!("Sensor.ino.{suffix}");
            std::fs::write(dir.join(&file), suffix).unwrap();
            hashes[&file] = json!(checksum(suffix.as_bytes()));
        }
        let manifest = |board: &str| {
            std::fs::write(
                dir.join("manifest.json"),
                json!({"target":board,"sha256":hashes}).to_string(),
            )
            .unwrap()
        };
        manifest("esp32:esp32:esp32c3");
        let r = super::super::tests::registry(p, ApprovalPolicy::default());
        let args = json!({"path":"firmware-1.0.0"});
        let info = r.call("inspect_release", args.clone()).await.unwrap();
        assert_eq!(info["files"].as_object().unwrap().len(), 3);
        manifest("esp32:esp32:esp32c3:EraseFlash=all");
        assert!(r.call("inspect_release", args.clone()).await.is_err());
        manifest("esp32:esp32:esp32c3");
        std::fs::write(dir.join("Sensor.ino.partitions.bin"), "corrupt").unwrap();
        assert!(r.call("inspect_release", args).await.is_err());
    }

    #[tokio::test]
    async fn pio_review_binds_the_environment_and_config() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let ini = root.join("platformio.ini");
        let config = "[env:blink]\nplatform=atmelavr\nboard=uno\nframework=arduino";
        std::fs::write(&ini, config).unwrap();
        let recipe = kiln_build::platformio::RecoveryRecipe::read(root, "blink").unwrap();
        std::fs::create_dir(root.join("release")).unwrap();
        std::fs::write(root.join("release/firmware.hex"), "image").unwrap();
        std::fs::write(root.join("release/manifest.json"),json!({"target":"blink","platformio":recipe,"sha256":{"firmware.hex":checksum(b"image")}}).to_string()).unwrap();
        let r =
            super::super::tests::registry(Project::open(root).unwrap(), ApprovalPolicy::default());
        let args = json!({"path":"release"});
        let info = r.call("inspect_release", args.clone()).await.unwrap();
        assert_eq!(info["platformio"]["board"], "uno");
        assert_ne!(info["sha256"], checksum(b"image"));
        r.call("select_board", json!({"environment":"blink"}))
            .await
            .unwrap();
        let mut restore = json!({"path":"release","environment":"other","sha256":info["sha256"],"usb_id":"absent","port":"absent"});
        assert!(r
            .call_approved("restore_release", restore.clone())
            .await
            .unwrap_err()
            .to_string()
            .contains("target"));
        restore["environment"] = json!("blink");
        restore["sha256"] = json!("stale");
        assert!(r
            .call_approved("restore_release", restore)
            .await
            .unwrap_err()
            .to_string()
            .contains("reviewed"));
        std::fs::write(&ini, config.replace("uno", "megaatmega2560")).unwrap();
        assert!(r.call("inspect_release", args).await.is_err());
    }

    #[tokio::test]
    async fn pico_copy_rechecks_board_digest_and_destination() {
        let tmp = tempfile::tempdir().unwrap();
        let p = Project::create_arduino(tmp.path(), "Blink").unwrap();
        let folder = p.root().join("release");
        std::fs::create_dir(&folder).unwrap();
        let mut data = vec![0u8; 512];
        for (pos, value) in [
            (0, 0x0a324655u32),
            (4, 0x9e5d5157),
            (8, 0x2000),
            (12, 0x10000000),
            (16, 256),
            (24, 1),
            (28, 0xe48bff56),
            (508, 0x0ab16f30),
        ] {
            data[pos..pos + 4].copy_from_slice(&value.to_le_bytes());
        }
        let hash = checksum(&data);
        std::fs::write(folder.join("Blink.ino.uf2"), &data).unwrap();
        let target = "rp2040:rp2040:rpipico";
        std::fs::write(
            folder.join("manifest.json"),
            json!({"target":target,"sha256":{"Blink.ino.uf2":hash}}).to_string(),
        )
        .unwrap();
        let r = super::super::tests::registry(p, ApprovalPolicy::default());
        let d = tempfile::tempdir().unwrap();
        let drive = d.path();
        std::fs::write(
            drive.join("INFO_UF2.TXT"),
            "Model: Raspberry Pi RP2\r\nBoard-ID: RPI-RP2\r\n",
        )
        .unwrap();
        assert!(r.copy_pico("release", &hash, drive).await.is_err());
        r.call("select_board", json!({"fqbn":target}))
            .await
            .unwrap();
        assert!(r.copy_pico("release", "stale", drive).await.is_err());
        assert!(r.copy_pico("release", &hash, tmp.path()).await.is_err());
        let report = r.copy_pico("release", &hash, drive).await.unwrap();
        assert_eq!(report["readback"], false);
        assert_eq!(std::fs::read(drive.join("KILN.UF2")).unwrap(), data);
        assert!(r.copy_pico("release", &hash, drive).await.is_err());
    }

    #[tokio::test]
    async fn uf2_is_inspection_only() {
        let tmp = tempfile::tempdir().unwrap();
        let p = Project::create_arduino(tmp.path(), "Blink").unwrap();
        let folder = p.root().join("release");
        std::fs::create_dir(&folder).unwrap();
        let mut data = vec![0u8; 1024];
        for i in 0..2 {
            for (off, value) in [
                (0, 0x0a324655u32),
                (4, 0x9e5d5157),
                (8, 0x2000),
                (12, 256 * i),
                (16, 256),
                (20, i),
                (24, 2),
                (28, 123),
                (508, 0x0ab16f30),
            ] {
                let pos = i as usize * 512 + off;
                data[pos..pos + 4].copy_from_slice(&value.to_le_bytes());
            }
        }
        std::fs::write(folder.join("Blink.ino.uf2"), &data).unwrap();
        std::fs::write(
            folder.join("manifest.json"),
            json!({"target":"example:chip:board","sha256":{"Blink.ino.uf2":checksum(&data)}})
                .to_string(),
        )
        .unwrap();
        let registry = super::super::tests::registry(p, ApprovalPolicy::default());
        let args = json!({"path":"release"});
        let report = registry
            .call("inspect_release", args.clone())
            .await
            .unwrap();
        assert_eq!(report["uf2"]["blocks"], 2);
        assert!(registry
            .call_approved("restore_release", args)
            .await
            .unwrap_err()
            .to_string()
            .contains("inspection only"));
        for offset in [0, 4, 8, 508, 512 + 20, 512 + 28, 512 + 24, 512 + 13] {
            let mut bad = data.clone();
            bad[offset] ^= 1;
            assert!(uf2_info(&bad).is_err());
        }
        assert!(uf2_info(&data[..1023]).is_err());
    }
}
