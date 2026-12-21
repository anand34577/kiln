use crate::{run_capture, ArduinoBackend, BuildError, CommandSpec, Result};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Catalog {
    #[default]
    Boards,
    Libraries,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    List,
    Refresh,
    Search,
    Install,
    Remove,
}

impl Operation {
    pub fn label(self) -> &'static str {
        match self {
            Self::List => "Installed",
            Self::Refresh => "Update index",
            Self::Search => "Search",
            Self::Install => "Install",
            Self::Remove => "Remove",
        }
    }
}

impl ArduinoBackend {
    pub async fn install_core(&self, core: &str) -> Result<String> {
        self.install_core_job(core, None).await
    }

    pub async fn install_core_job(
        &self,
        core: &str,
        job: Option<kiln_core::JobHandle>,
    ) -> Result<String> {
        let mut cli = self.clone();
        if let Some(url) = crate::catalog::index(core.split('@').next().unwrap_or(core)) {
            cli.add_index(url);
            cli.package_job(Catalog::Boards, Operation::Refresh, "", job.clone())
                .await?;
        }
        cli.package_job(Catalog::Boards, Operation::Install, core, job)
            .await
    }

    fn package_command(&self, catalog: Catalog, op: Operation, query: &str) -> Result<CommandSpec> {
        let group = match catalog {
            Catalog::Boards => "core",
            Catalog::Libraries => "lib",
        };
        let cmd = self.command(group);
        let name = query.trim();
        match op {
            Operation::List => return Ok(cmd.arg("list")),
            Operation::Refresh => return Ok(cmd.arg("update-index")),
            _ => {}
        }
        if name.is_empty()
            || name.starts_with('-')
            || name.len() > 160
            || name.chars().any(char::is_control)
        {
            return Err(BuildError::InvalidRequest(
                "Enter a package name or board ID.".into(),
            ));
        }
        if op == Operation::Search {
            let term = if catalog == Catalog::Libraries {
                format!("name:{name}")
            } else {
                name.into()
            };
            return Ok(cmd.arg("search").arg(term));
        }
        if name.contains(['/', '\\'])
            || name.contains("..")
            || name.contains("://")
            || (catalog == Catalog::Boards && name.split(':').count() != 2)
            || (catalog == Catalog::Libraries && name.contains(':'))
            || (op == Operation::Remove && name.contains('@'))
        {
            return Err(BuildError::InvalidRequest(
                "Use a registry name. Include @version only for installation.".into(),
            ));
        }
        Ok(cmd
            .arg(if op == Operation::Install {
                "install"
            } else {
                "uninstall"
            })
            .arg(name))
    }

    pub async fn packages(&self, catalog: Catalog, op: Operation, query: &str) -> Result<String> {
        self.package_job(catalog, op, query, None).await
    }

    pub async fn library_catalog(&self, op: Operation, query: &str) -> Result<String> {
        debug_assert!(matches!(op, Operation::List | Operation::Search));
        let cmd = self
            .package_command(Catalog::Libraries, op, query)?
            .arg("--json");
        let bytes = crate::process::capture_json(&cmd).await?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    async fn package_job(
        &self,
        catalog: Catalog,
        op: Operation,
        query: &str,
        job: Option<kiln_core::JobHandle>,
    ) -> Result<String> {
        let cmd = self.package_command(catalog, op, query)?;
        let result = if let Some(handle) = job {
            if handle.is_cancelled() {
                return Err(BuildError::Cancelled);
            }
            let token = handle.cancellation();
            crate::run_streaming(&cmd, Some(handle), token).await?
        } else {
            run_capture(&cmd).await?
        };
        if !result.success {
            return Err(BuildError::Backend(result.output));
        }
        Ok(result.output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registry_commands_preserve_spaces_and_reject_options() {
        let cli = ArduinoBackend::new("arduino-cli".into(), vec![]);
        let cmd = cli
            .package_command(Catalog::Libraries, Operation::Install, "Arduino Json@1.0")
            .unwrap();
        assert_eq!(cmd.args.last().unwrap(), "Arduino Json@1.0");
        for query in ["--git-url", "../local", "https://example.org", ""] {
            assert!(cli
                .package_command(Catalog::Libraries, Operation::Install, query)
                .is_err());
        }
        assert!(cli
            .package_command(Catalog::Boards, Operation::Install, "arduino:avr@1.8.8")
            .is_ok());
    }

    #[tokio::test]
    #[ignore = "Requires network and Arduino CLI. Uses a temporary Arduino profile."]
    async fn isolated_servo_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let cli = ArduinoBackend::new("arduino-cli".into(), vec![]);
        for op in [
            Operation::Refresh,
            Operation::Search,
            Operation::Install,
            Operation::List,
            Operation::Remove,
        ] {
            let spec = cli
                .package_command(Catalog::Libraries, op, "Servo")
                .unwrap()
                .env(
                    "ARDUINO_DIRECTORIES_DATA",
                    dir.path().join("data").display().to_string(),
                )
                .env(
                    "ARDUINO_DIRECTORIES_USER",
                    dir.path().join("user").display().to_string(),
                )
                .env(
                    "ARDUINO_DIRECTORIES_DOWNLOADS",
                    dir.path().join("downloads").display().to_string(),
                );
            let result = run_capture(&spec).await.unwrap();
            assert!(result.success, "{op:?} {}", result.output);
            if matches!(op, Operation::Search | Operation::List) {
                assert!(result.output.contains("Servo"));
            }
        }
    }
}
