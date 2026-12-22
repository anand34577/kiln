//! Recovery never executes a project's hooks or builds its current sources.
use super::*;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs};

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RecoveryRecipe {
    environment: String,
    board: String,
    platform: String,
    config_sha256: String,
}

impl RecoveryRecipe {
    pub fn read(root: &Path, environment: &str) -> Result<Self> {
        let invalid = || {
            BuildError::InvalidRequest("Use a supported AVR, ESP32-C3 or STM32 serial environment without custom scripts, boards or upload overrides. Check the pinned platform and board in the workbench guide.".into())
        };
        let path = root.join("platformio.ini");
        let overrides = [
            "PLATFORMIO_BUILD_DIR",
            "PLATFORMIO_BOARDS_DIR",
            "PLATFORMIO_EXTRA_SCRIPTS",
            "PLATFORMIO_UPLOAD_FLAGS",
            "PLATFORMIO_UPLOAD_PROTOCOL",
            "PLATFORMIO_UPLOAD_COMMAND",
            "PLATFORMIO_PROJECT_CONF",
        ]
        .iter()
        .any(|key| std::env::var_os(key).is_some());
        if overrides
            || root.join("boards").try_exists()?
            || path.is_symlink()
            || !path.is_file()
            || path.metadata()?.len() > 65536
            || environment.is_empty()
            || environment.len() > 64
            || !environment
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            return Err(invalid());
        }
        let ini = fs::read_to_string(path)?;
        let mut active = false;
        let mut found = false;
        let mut options = BTreeMap::new();
        for line in ini
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with([';', '#']))
        {
            if line.starts_with('[') {
                let name = line
                    .strip_prefix("[env:")
                    .and_then(|n| n.strip_suffix(']'))
                    .ok_or_else(invalid)?;
                active = name == environment;
                if active && found {
                    return Err(invalid());
                }
                found |= active;
            } else if active {
                let (key, value) = line.split_once('=').ok_or_else(invalid)?;
                let key = key.trim();
                if !matches!(
                    key,
                    "platform"
                        | "board"
                        | "framework"
                        | "upload_protocol"
                        | "monitor_speed"
                        | "lib_deps"
                        | "build_flags"
                ) || options.insert(key, value.trim()).is_some()
                {
                    return Err(invalid());
                }
            }
        }
        let board = *options.get("board").ok_or_else(invalid)?;
        let platform = *options.get("platform").ok_or_else(invalid)?;
        let (family, version) = platform
            .split_once('@')
            .map_or((platform, None), |(p, v)| (p, Some(v)));
        let supported = match (
            family,
            version,
            board,
            options.get("upload_protocol").copied(),
        ) {
            (
                "atmelavr",
                _,
                "uno" | "nanoatmega328" | "nanoatmega328new" | "megaatmega2560",
                None,
            ) => true,
            ("espressif32", Some("6.9.0"), "esp32-c3-devkitm-1", None) => {
                !root.join("partitions.csv").try_exists()?
                    && !root.join("bootloader.bin").try_exists()?
            }
            ("ststm32", Some("12.1.1"), "blackpill_f103c8", Some("serial")) => true,
            _ => false,
        };
        if !supported
            || version.is_some_and(|v| {
                v.split('.').count() != 3
                    || v.split('.')
                        .any(|part| part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()))
            })
            || options.get("framework") != Some(&"arduino")
        {
            return Err(invalid());
        }
        Ok(Self {
            environment: environment.into(),
            board: board.into(),
            platform: platform.into(),
            config_sha256: Sha256::digest(ini.as_bytes())
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
        })
    }

    pub fn images(&self) -> &'static [&'static str] {
        match self.board.as_str() {
            "esp32-c3-devkitm-1" => &["bootloader.bin", "partitions.bin", "firmware.bin"],
            "blackpill_f103c8" => &["firmware.bin"],
            _ => &["firmware.hex"],
        }
    }

    pub fn validate_image(&self, name: &str, data: &[u8]) -> Result<()> {
        let valid = match (self.board.as_str(), name) {
            ("esp32-c3-devkitm-1", "partitions.bin") => {
                let hash: String = Sha256::digest(data)
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect();
                hash == "148b959cbff1c38aa8e1d5c0ba9d612c54997b945e56a63f41223eef650653a1"
            }
            ("esp32-c3-devkitm-1", "bootloader.bin" | "firmware.bin") => {
                let limit = if name == "bootloader.bin" {
                    0x8000
                } else {
                    0x140000
                };
                (24..=limit).contains(&data.len()) && data[0] == 0xe9 && data[12..14] == [5, 0]
            }
            ("blackpill_f103c8", "firmware.bin") => {
                if !(8..=65536).contains(&data.len()) {
                    return Err(BuildError::InvalidRequest(
                        "STM32 image must fit in 64 KiB".into(),
                    ));
                }
                let sp = u32::from_le_bytes(data[..4].try_into().unwrap());
                let reset = u32::from_le_bytes(data[4..8].try_into().unwrap());
                (0x20000000..=0x20005000).contains(&sp)
                    && reset & 1 == 1
                    && (0x08000000..0x08000000 + data.len() as u32).contains(&reset)
            }
            (_, "firmware.hex") => self.images() == ["firmware.hex"] && !data.is_empty(),
            _ => false,
        };
        if valid {
            Ok(())
        } else {
            Err(BuildError::InvalidRequest(format!(
                "Incompatible {name} for {}. Verify the board and default layout.",
                self.board
            )))
        }
    }

    pub(super) fn stage(&self, root: &Path, source: &Path) -> Result<PathBuf> {
        fs::create_dir(root.join("src"))?;
        fs::write(
            root.join("platformio.ini"),
            format!(
                "[env:{}]\nplatform = {}\nboard = {}\nframework = arduino\n",
                self.environment, self.platform, self.board
            ),
        )?;
        let extra = match self.board.as_str() {
            "esp32-c3-devkitm-1" => {
                fs::write(root.join("images.py"), include_str!("images.py"))?;
                "extra_scripts = pre:images.py\n"
            }
            "blackpill_f103c8" => "upload_protocol = serial\n",
            _ => "",
        };
        use std::io::Write;
        fs::OpenOptions::new()
            .append(true)
            .open(root.join("platformio.ini"))?
            .write_all(extra.as_bytes())?;
        let dir = platformio_build_dir(root, &self.environment);
        fs::create_dir_all(&dir)?;
        for name in self.images() {
            let data = fs::read(source.join(name))?;
            self.validate_image(name, &data)?;
            fs::write(dir.join(name), data)?;
        }
        Ok(dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    #[ignore = "requires PlatformIO and a built Uno fixture"]
    async fn real_nobuild_preserves_archive() {
        let project = PathBuf::from(std::env::var_os("KILN_PIO_PROJECT").unwrap());
        let recipe = RecoveryRecipe::read(&project, "uno").unwrap();
        let source = platformio_build_dir(&project, "uno");
        let expected = fs::read(source.join("firmware.hex")).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let dir = recipe.stage(temp.path(), &source).unwrap();
        let cmd = PlatformIoBackend::new("pio".into(), true).recovery_command(temp.path(), "uno");
        assert!(!cmd.args.iter().any(|a| a == "upload"));
        let result = run_capture(&cmd).await.unwrap();
        assert!(result.success, "{}", result.output);
        assert_eq!(expected, fs::read(dir.join("firmware.hex")).unwrap());
        assert!(!dir.join("firmware.elf").exists());
    }

    #[tokio::test]
    #[ignore = "requires built ESP32-C3 and BlackPill fixtures"]
    async fn vendor_recipes_preserve_checked_binary_images() {
        for (var, env) in [("KILN_C3_PROJECT", "c3"), ("KILN_STM_PROJECT", "f103")] {
            let project = PathBuf::from(std::env::var_os(var).unwrap());
            let recipe = RecoveryRecipe::read(&project, env).unwrap();
            let source = platformio_build_dir(&project, env);
            let temp = tempfile::Builder::new()
                .prefix("kiln recipe ")
                .tempdir()
                .unwrap();
            let dir = recipe.stage(temp.path(), &source).unwrap();
            let cmd = PlatformIoBackend::new("pio".into(), true)
                .recovery_command(temp.path(), env)
                .args(["--target", "envdump"]);
            assert!(!cmd.args.iter().any(|a| a == "upload"));
            let result = run_capture(&cmd).await.unwrap();
            assert!(result.success, "{}", result.output);
            let flags = result
                .output
                .split("'UPLOADERFLAGS':")
                .nth(1)
                .unwrap()
                .split(']')
                .next()
                .unwrap();
            if env == "c3" {
                for part in [
                    "bootloader.bin",
                    "partitions.bin",
                    "boot_app0.bin",
                    "0xe000",
                    "0x8000",
                    "0x0000",
                ] {
                    assert!(flags.contains(part), "{flags}");
                }
            } else {
                assert!(
                    flags.contains("0x08000000") && result.output.contains("stm32flash"),
                    "{flags}"
                );
            }
            for name in recipe.images() {
                assert_eq!(
                    fs::read(source.join(name)).unwrap(),
                    fs::read(dir.join(name)).unwrap()
                );
            }
            assert!(!dir.join("firmware.elf").exists());
        }
    }

    #[test]
    fn binary_recipes_reject_ambiguous_layouts() {
        let dir = tempfile::tempdir().unwrap();
        let ini = dir.path().join("platformio.ini");
        let config =
            "[env:c3]\nboard=esp32-c3-devkitm-1\nplatform=espressif32@6.9.0\nframework=arduino";
        fs::write(&ini, config).unwrap();
        let recipe = RecoveryRecipe::read(dir.path(), "c3").unwrap();
        for name in recipe.images() {
            assert!(recipe.validate_image(name, &[0; 32]).is_err());
        }
        fs::write(&ini, config.replace("@6.9.0", "")).unwrap();
        assert!(RecoveryRecipe::read(dir.path(), "c3").is_err());
        fs::write(&ini, config).unwrap();
        fs::write(dir.path().join("partitions.csv"), "custom").unwrap();
        assert!(RecoveryRecipe::read(dir.path(), "c3").is_err());
        let stm = "[env:f103]\nboard=blackpill_f103c8\nplatform=ststm32@12.1.1\nframework=arduino";
        fs::write(&ini, stm).unwrap();
        assert!(RecoveryRecipe::read(dir.path(), "f103").is_err());
        fs::write(&ini, format!("{stm}\nupload_protocol=serial")).unwrap();
        let recipe = RecoveryRecipe::read(dir.path(), "f103").unwrap();
        assert!(recipe.validate_image("firmware.bin", &[0; 32]).is_err());
        assert!(recipe.validate_image("firmware.bin", &[0; 65537]).is_err());
    }

    #[test]
    fn recovery_is_source_free_and_rejects_overrides() {
        let project = tempfile::tempdir().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = project.path().join("platformio.ini");
        let ini="[env:demo]\nplatform=atmelavr@5.3.0\nboard=uno\nframework=arduino\nbuild_flags=-DLOCAL";
        fs::write(&path, ini).unwrap();
        fs::write(project.path().join("firmware.hex"), "reviewed").unwrap();
        let recipe = RecoveryRecipe::read(project.path(), "demo").unwrap();
        let build = recipe.stage(dir.path(), project.path()).unwrap();
        assert_eq!(fs::read(build.join("firmware.hex")).unwrap(), b"reviewed");
        assert!(!fs::read_to_string(dir.path().join("platformio.ini"))
            .unwrap()
            .contains("LOCAL"));
        let command =
            PlatformIoBackend::new("pio".into(), true).recovery_command(dir.path(), "demo");
        assert!(command.args.iter().any(|a| a == "nobuild"));
        assert!(command.args.iter().any(|a| a == "--disable-auto-clean"));
        for extra in [
            "extra_scripts=x",
            "upload_flags=-e",
            "board=uno",
            "[env]",
            "[platformio]",
        ] {
            fs::write(&path, format!("{ini}\n{extra}")).unwrap();
            assert!(RecoveryRecipe::read(project.path(), "demo").is_err());
        }
    }
}
