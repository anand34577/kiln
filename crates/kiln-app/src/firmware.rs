use crate::{
    app::{ConsoleTab, KilnApp},
    components::{text_button, ButtonKind},
    studio::heading,
    theme::palette,
};
use egui::Ui;
use kiln_build::{BuildResult, SizeReport};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Default, Clone, Serialize, Deserialize, PartialEq)]
pub struct Profile {
    target: String,
    baud: u32,
    device: String,
    warnings: String,
    flash: u64,
    ram: u64,
}
#[derive(Default)]
pub struct Builds {
    pub profile: String,
    pub image: Image,
    pub header: Option<Header>,
    flash: u64,
    ram: u64,
    queue: VecDeque<String>,
    restore: Option<String>,
    pub reports: Vec<(String, bool)>,
    extra: String,
}
pub type Header = tempfile::TempDir;
#[derive(Default)]
pub struct Image {
    pub target: String,
    recipe: Option<kiln_build::platformio::RecoveryRecipe>,
    pub binaries: BTreeMap<String, Arc<Vec<u8>>>,
    profile: String,
    size: SizeReport,
    revision: String,
    pub created: String,
    approved: bool,
}
pub fn digest(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
impl Image {
    pub fn capture(
        root: &Path,
        target: String,
        profile: String,
        result: Option<&BuildResult>,
    ) -> Self {
        let Some(b) = result.filter(|r| r.success) else {
            return Self::default();
        };
        let mut binaries = BTreeMap::new();
        let mut left = 64 * 1024 * 1024;
        for p in &b.artifacts {
            if !matches!(
                p.extension().and_then(|e| e.to_str()),
                Some("bin" | "hex" | "uf2" | "elf")
            ) || p.is_symlink()
            {
                continue;
            }
            if p.parent() != Some(b.build_dir.as_path()) {
                continue;
            }
            if let Some(n) = p.file_name().and_then(|x| x.to_str()) {
                if let Ok(meta) = p.metadata() {
                    if meta.len() > left || meta.len() == 0 {
                        continue;
                    }
                }
                if let Ok(bytes) = fs::read(p) {
                    left = left.saturating_sub(bytes.len() as u64);
                    binaries.insert(n.into(), Arc::new(bytes));
                }
            }
        }
        let mut git = std::process::Command::new("git");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            git.creation_flags(0x08000000);
        }
        let revision = git
            .current_dir(root)
            .args(["rev-parse", "HEAD"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .unwrap_or_else(|| "unversioned".into());
        Self {
            recipe: kiln_build::platformio::RecoveryRecipe::read(root, &target).ok(),
            target,
            profile,
            binaries,
            revision,
            created: chrono::Utc::now().to_rfc3339(),
            size: b.size.clone(),
            approved: true,
        }
    }
    fn archive_in_project(&self, root: &Path, version: &str) -> anyhow::Result<String> {
        let _guard = kiln_build::backend::project_lock(root)?;
        let dir = self.archive(&root.join(".kiln"), version)?;
        Ok(dir
            .strip_prefix(root)?
            .to_string_lossy()
            .replace(std::path::MAIN_SEPARATOR, "/"))
    }

    fn archive(&self, parent: &Path, version: &str) -> anyhow::Result<PathBuf> {
        let v = semver::Version::parse(version)?;
        anyhow::ensure!(!self.binaries.is_empty(), "Verify first");
        let dir = parent.join(format!("firmware-{v}"));
        fs::create_dir(&dir)?;
        let mut hashes = BTreeMap::new();
        for (name, bytes) in &self.binaries {
            fs::write(dir.join(name), bytes.as_slice())?;
            hashes.insert(name, digest(bytes));
        }
        let manifest = serde_json::json!({"version":v,"platformio":self.recipe,"git_head":self.revision,"target":self.target,"profile":self.profile,"built_utc":self.created,"size":self.size,"sha256":hashes});
        fs::write(
            dir.join("manifest.json"),
            serde_json::to_vec_pretty(&manifest)?,
        )?;
        Ok(dir)
    }
}
fn exceeds(used: Option<u64>, budget: u64) -> bool {
    budget > 0 && used.is_some_and(|n| n > budget)
}
impl KilnApp {
    fn profile(&self) -> Profile {
        Profile {
            target: self.current_target().map(|t| t.id).unwrap_or_default(),
            device: self.studio.cfg.selected.clone(),
            baud: self.baud_rate,
            warnings: self.settings.warning_level.clone(),
            flash: self.builds.flash,
            ram: self.builds.ram,
        }
    }
    pub fn restore_profile(&mut self) {
        let name = self.studio.cfg.active.clone();
        let Some(p) = self.studio.cfg.profiles.get(&name).cloned() else {
            return;
        };
        self.builds.profile = name.clone();
        self.studio.profile_name = name;
        self.builds.flash = p.flash;
        self.builds.ram = p.ram;
        self.baud_rate = p.baud;
        self.studio.cfg.selected = p.device;
        self.settings.warning_level = p.warnings;
        let target = self
            .project
            .as_ref()
            .and_then(|p| kiln_build::arduino::locked_board(p.root()))
            .unwrap_or(p.target);
        self.select_target(target);
        self.match_device();
    }
    pub fn budget_ui(&self, ui: &mut Ui) {
        let b = &self.builds;
        if b.image.target.is_empty() {
            ui.weak("A successful build adds flash and RAM usage here.");
            return;
        }
        ui.weak(format!("Last successful build · {}", b.image.target));
        let s = &b.image.size;
        let (flash_change, ram_change) = self.last_size_change(&b.image.target);
        for (label, used, total, limit, change) in [
            ("Flash", s.flash_used, s.flash_total, b.flash, flash_change),
            ("RAM", s.ram_used, s.ram_total, b.ram, ram_change),
        ] {
            if let Some(n) = used {
                let c = palette(self.settings.theme);
                let warn = exceeds(used, limit);
                let cap = if limit != 0 { Some(limit) } else { total };
                // A build that grew or shrank says so beside the size.
                let grown = match change {
                    Some(change) if change != 0 => format!("   {change:+} B since last"),
                    _ => String::new(),
                };
                let info = if let Some(cap) = cap {
                    format!(
                        "{label}   {n} / {cap} B{grown}{}",
                        if warn { "   Over budget" } else { "" }
                    )
                } else {
                    format!("{label}   {n} B{grown}")
                };
                ui.label(info);
                ui.add(
                    egui::ProgressBar::new(n as f32 / cap.unwrap_or(n).max(1) as f32)
                        .desired_height(7.)
                        .fill(if warn { c.warning } else { c.secondary }),
                );
            }
        }
    }
    pub fn builds_ui(&mut self, ui: &mut Ui) {
        let idle = !self.busy && !self.agent_busy && !self.packages.running;
        heading(
            ui,
            "Project profiles",
            "Save this target, USB identity, baud rate, warning level and memory limits together.",
        );
        ui.horizontal_wrapped(|ui| {
            for name in ["Development", "Testing", "Staging", "Production"] {
                if ui
                    .selectable_label(self.studio.profile_name == name, name)
                    .clicked()
                {
                    self.studio.profile_name = name.into();
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.studio.profile_name).desired_width(140.));
            let name = self.studio.profile_name.trim().to_owned();
            if ui
                .add_enabled(
                    idle && !name.is_empty() && self.current_target().is_ok(),
                    egui::Button::new("Save current settings"),
                )
                .clicked()
            {
                let p = self.profile();
                self.studio.cfg.profiles.insert(name.clone(), p);
                self.studio.cfg.active = name.clone();
                self.builds.profile = name;
            }
        });
        for (name, p) in self.studio.cfg.profiles.clone() {
            ui.horizontal_wrapped(|ui| {
                if text_button(
                    ui,
                    "Apply",
                    ButtonKind::Secondary,
                    idle && !self.monitoring(),
                )
                .clicked()
                {
                    self.studio.cfg.active = name.clone();
                    self.restore_profile();
                }
                ui.strong(&name);
                ui.weak(format!("{} · {} baud", p.target, p.baud));
                if text_button(ui, "Remove", ButtonKind::Quiet, true).clicked() {
                    self.studio.cfg.profiles.remove(&name);
                    if self.studio.cfg.active == name {
                        self.studio.cfg.active.clear();
                        self.builds.profile.clear();
                    }
                }
            });
        }
        heading(
            ui,
            "Memory budgets",
            "Enter bytes, or leave zero to show board capacity. Save the profile to keep changes.",
        );
        ui.horizontal_wrapped(|ui| {
            for (n, b) in [
                ("Flash", &mut self.builds.flash),
                ("RAM", &mut self.builds.ram),
            ] {
                ui.label(n);
                ui.add(egui::DragValue::new(b).speed(100.));
            }
        });
        self.budget_ui(ui);
        heading(ui,"Build matrix","Add each selected board or environment. Verify all builds in sequence without uploading.");
        ui.horizontal_wrapped(|ui| {
            if text_button(ui, "Add current", ButtonKind::Secondary, true).clicked() {
                if let Ok(t) = self.current_target() {
                    if !self.studio.cfg.matrix.contains(&t.id) {
                        self.studio.cfg.matrix.push(t.id);
                    }
                }
            }
            ui.add(
                egui::TextEdit::singleline(&mut self.builds.extra)
                    .desired_width(180.)
                    .hint_text("FQBN or environment"),
            );
            let id = self.builds.extra.trim().to_string();
            if ui
                .add_enabled(
                    !id.is_empty() && !self.studio.cfg.matrix.contains(&id),
                    egui::Button::new("Add"),
                )
                .clicked()
            {
                self.studio.cfg.matrix.push(id);
                self.builds.extra.clear();
            }
        });
        for target in self.studio.cfg.matrix.clone() {
            ui.horizontal_wrapped(|ui| {
                if text_button(ui, "Remove", ButtonKind::Quiet, true).clicked() {
                    self.studio.cfg.matrix.retain(|x| x != &target);
                }
                ui.monospace(&target);
                if let Some((_, ok)) = self.builds.reports.iter().find(|(id, _)| id == &target) {
                    ui.label(if *ok { "Passed" } else { "Failed" });
                }
            });
        }
        if text_button(
            ui,
            "Verify all",
            ButtonKind::Secondary,
            idle && !self.studio.cfg.matrix.is_empty(),
        )
        .clicked()
        {
            if let Ok(t) = self.current_target() {
                self.start_matrix(t.id);
                self.open_dock(ConsoleTab::Output);
            }
        }
        if self.builds.restore.is_some()
            && text_button(ui, "Stop matrix", ButtonKind::Secondary, true).clicked()
        {
            self.builds.queue.clear();
            if let Some(id) = self.active_build {
                let _ = self.jobs.cancel(id);
            }
        }
    }
    pub(crate) fn start_matrix(&mut self, original: String) {
        self.builds.restore = Some(original);
        self.builds.reports.clear();
        self.builds.queue = self.studio.cfg.matrix.clone().into();
        self.next_matrix();
    }
    fn matrix_target(&mut self, id: String) {
        if self
            .project
            .as_ref()
            .is_some_and(|p| p.kind() == kiln_project::ProjectKind::Arduino)
        {
            self.selected_board = id;
        } else {
            self.selected_environment = id;
        }
        self.sync_target();
    }
    fn next_matrix(&mut self) {
        if let Some(t) = self.builds.queue.pop_front() {
            self.matrix_target(t);
            self.start_build(false, false);
            if self.busy {
                return;
            }
            self.builds.queue.clear();
        }
        if let Some(original) = self.builds.restore.take() {
            self.matrix_target(original);
        }
    }
    pub fn finish_matrix_step(&mut self, ok: bool, stopped: bool) {
        let b = &mut self.builds;
        let size = &b.image.size;
        if exceeds(size.flash_used, b.flash) || exceeds(size.ram_used, b.ram) {
            self.error = Some("Memory budget exceeded. Review Builds or History.".into());
        }
        if b.restore.is_some() {
            let id = if ok {
                b.image.target.clone()
            } else {
                self.current_target().map(|t| t.id).unwrap_or_default()
            };
            self.builds.reports.push((id, ok));
            if stopped {
                self.builds.queue.clear();
            }
            self.next_matrix();
        }
    }
    pub fn releases_ui(&mut self, ui: &mut Ui) {
        if self
            .project
            .as_ref()
            .is_some_and(|p| p.kind() == kiln_project::ProjectKind::MicroPython)
        {
            heading(
                ui,
                "MicroPython deployment",
                "Keep versioned copies of your Python files. Review and deploy them from Devices.",
            );
            if text_button(ui, "Review files", ButtonKind::Secondary, true).clicked() {
                self.review_python();
            }
            return;
        }
        self.recovery_ui(ui);
        ui.separator();
        heading(ui,"Firmware releases","Archive the last successful desktop build with its target, Git HEAD, sizes and SHA-256 checksums.");
        let image = &self.builds.image;
        if !image.approved || image.binaries.is_empty() {
            if text_button(ui, "Verify to create firmware", ButtonKind::Secondary, true).clicked() {
                self.run_build(false);
            }
            return;
        }
        ui.monospace(format!(
            "{} · {}\n{}",
            image.target, image.created, image.revision
        ));
        for (n, data) in &image.binaries {
            ui.label(format!("{n}    {} bytes", data.len()));
        }
        if self
            .project
            .as_ref()
            .is_some_and(|p| p.kind() == kiln_project::ProjectKind::PlatformIo)
            && image.recipe.is_none()
        {
            ui.label(
                "Archive only. This PlatformIO configuration has no supported restore recipe.",
            );
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Version");
            ui.add(egui::TextEdit::singleline(&mut self.studio.version).desired_width(100.));
            if text_button(ui, "Archive in project", ButtonKind::Secondary, true)
                .on_hover_text("Save under .kiln and fill in the inspection path")
                .clicked()
            {
                if let Some(project) = &self.project {
                    self.studio.notice = match image.archive_in_project(project.root(), &self.studio.version) {
                        Ok(path) => {
                            self.studio.ops.release.clone_from(&path);
                            format!("Saved {path}. Keep a separate backup and inspect before restoring.")
                        }
                        Err(error) => error.to_string(),
                    };
                }
            }
            if text_button(ui, "Archive release…", ButtonKind::Secondary, true).clicked() {
                if let Some(p) = rfd::FileDialog::new().pick_folder() {
                    self.studio.notice = match image.archive(&p, &self.studio.version) {
                        Ok(dir) => format!("Archived in {}", dir.display()),
                        Err(e) => e.to_string(),
                    };
                }
            }
        });
        self.ota_ui(ui);
    }
}
#[test]
fn release_is_immutable() {
    let tmp = tempfile::tempdir().unwrap();
    let mut i = Image::default();
    i.binaries.insert("a.bin".into(), Arc::new(vec![1, 2, 3]));
    assert!(i.archive(tmp.path(), "../bad").is_err());
    let d = i.archive(tmp.path(), "1.0.0").unwrap();
    assert_eq!(fs::read(d.join("a.bin")).unwrap(), [1, 2, 3]);
    assert!(i.archive(tmp.path(), "1.0.0").is_err());
    let project = kiln_project::Project::create_arduino(tmp.path(), "Local").unwrap();
    let relative = i.archive_in_project(project.root(), "1.2.3").unwrap();
    assert_eq!(relative, ".kiln/firmware-1.2.3");
    assert!(project
        .resolve(format!("{relative}/manifest.json"))
        .unwrap()
        .is_file());
    assert!(!project
        .files()
        .unwrap()
        .iter()
        .any(|path| path.ends_with("a.bin")));
    assert!(exceeds(Some(101), 100));
    assert!(!exceeds(Some(100), 100));
}
