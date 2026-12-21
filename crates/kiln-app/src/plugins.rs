//! The plugins dialog, and running a plugin's commands.

use std::path::PathBuf;

use egui::{Label, RichText, ScrollArea, Ui};
use kiln_plugin::{Gives, Plugin, Reads};
use kiln_project::diff::{counts, hunks, Hunk};

use crate::{
    app::{AppMessage, KilnApp},
    components::{app_palette, field, inset, segmented, text_button, ButtonKind},
    dialogs::dialog,
    panels::hint,
    plugin_catalog::{self, Listing},
    theme::{semibold, SPACE_SM, TEXT_BODY, TEXT_SMALL},
};

pub(crate) struct Answer {
    title: String,
    gives: Gives,
    file: Option<PathBuf>,
    before: String,
    after: Result<String, String>,
}

/// An answer on screen, with its changes worked out once.
struct Shown {
    answer: Answer,
    hunks: Vec<Hunk>,
}

#[derive(Default)]
pub(crate) struct Plugins {
    pub open: bool,
    found: Vec<Result<Plugin, (PathBuf, String)>>,
    running: bool,
    error: Option<String>,
    shown: Option<Shown>,
    discover: bool,
    catalog: Vec<Listing>,
    catalog_url: String,
    filter: String,
    fetching: bool,
    catalog_notice: String,
}

pub(crate) enum CatalogEvent {
    Fetched(String, Result<Vec<Listing>, String>),
    Installed(Result<String, String>),
}

impl Plugins {
    pub(crate) fn showing(&self) -> bool {
        self.open || self.shown.is_some()
    }
}

enum Act {
    Allow(String, String),
    Stop(String),
    Remove(Plugin),
    Add,
}

impl KilnApp {
    fn plugin_folder(&self) -> PathBuf {
        self.settings_store.path().with_file_name("plugins")
    }

    pub(crate) fn refresh_plugins(&mut self) {
        self.plugins.found = kiln_plugin::installed(&self.plugin_folder());
    }

    pub(crate) fn open_plugins(&mut self) {
        self.refresh_plugins();
        self.plugins.error = None;
        if self.plugins.catalog.is_empty() {
            self.plugins.catalog = plugin_catalog::starter_catalog();
            self.plugins
                .catalog_url
                .clone_from(&self.settings.plugin_catalog_url);
        }
        self.plugins.discover = self.plugins.found.is_empty();
        self.plugins.open = true;
    }

    fn fetch_plugin_catalog(&mut self, ctx: egui::Context) {
        let url = self.plugins.catalog_url.trim().to_owned();
        self.plugins.fetching = true;
        self.plugins.error = None;
        let sender = self.message_tx.clone();
        self.handle.spawn(async move {
            let result = plugin_catalog::fetch(&url).await;
            let _ = sender.send(AppMessage::PluginCatalog(CatalogEvent::Fetched(
                url, result,
            )));
            ctx.request_repaint();
        });
    }

    fn install_plugin_listing(&mut self, plugin: Listing, ctx: egui::Context) {
        self.plugins.fetching = true;
        self.plugins.error = None;
        let folder = self.plugin_folder();
        let sender = self.message_tx.clone();
        self.handle.spawn(async move {
            let result = async {
                let plugin = plugin.download().await?;
                tokio::task::spawn_blocking(move || {
                    plugin.install_new(&folder).map_err(|error| match error {
                        kiln_plugin::PluginError::Io(io)
                            if io.kind() == std::io::ErrorKind::AlreadyExists =>
                        {
                            "A plugin with this ID is already installed.".into()
                        }
                        error => error.to_string(),
                    })?;
                    Ok::<_, String>(plugin.manifest.id)
                })
                .await
                .map_err(|error| error.to_string())?
            }
            .await;
            let _ = sender.send(AppMessage::PluginCatalog(CatalogEvent::Installed(result)));
            ctx.request_repaint();
        });
    }

    pub(crate) fn plugin_catalog_event(&mut self, event: CatalogEvent) {
        self.plugins.fetching = false;
        self.plugins.error = None;
        match event {
            CatalogEvent::Fetched(url, Ok(catalog)) => {
                self.plugins.catalog_notice = format!("{} plugins in this catalog", catalog.len());
                self.plugins.catalog = catalog;
                self.settings.plugin_catalog_url = url;
                self.persist_preferences();
            }
            CatalogEvent::Installed(Ok(id)) => {
                self.settings.allowed_plugins.remove(&id);
                self.persist_preferences();
                self.refresh_plugins();
                self.plugins.discover = false;
                self.plugins.catalog_notice =
                    "Installed. Review its commands and choose Allow to enable it.".into();
            }
            CatalogEvent::Fetched(_, Err(error)) | CatalogEvent::Installed(Err(error)) => {
                self.plugins.error = Some(error);
            }
        }
    }

    /// Permission is for exactly this version of a plugin.
    fn allowed(&self, plugin: &Plugin) -> bool {
        self.settings.allowed_plugins.get(&plugin.manifest.id) == Some(&plugin.digest)
    }

    /// The commands of allowed plugins: plugin, command, title and plugin name.
    pub(crate) fn plugin_commands(&self) -> Vec<(String, String, String, String)> {
        let plugins = self.plugins.found.iter().flatten();
        plugins
            .filter(|plugin| self.allowed(plugin))
            .flat_map(|plugin| {
                let about = &plugin.manifest;
                about.commands.iter().map(|command| {
                    (
                        about.id.clone(),
                        command.id.clone(),
                        command.title.clone(),
                        about.name.clone(),
                    )
                })
            })
            .collect()
    }

    pub(crate) fn run_plugin(&mut self, id: &str, command: &str) {
        let plugin = self
            .plugins
            .found
            .iter()
            .flatten()
            .find(|plugin| plugin.manifest.id == id && self.allowed(plugin));
        let Some((plugin, command)) = plugin.and_then(|plugin| {
            let command = plugin.manifest.commands.iter().find(|c| c.id == command)?;
            Some((plugin.clone(), command.clone()))
        }) else {
            return;
        };
        if self.plugins.running {
            self.status = "A plugin is still running".into();
            return;
        }
        let (file, before) = match command.reads {
            Reads::Nothing => (None, String::new()),
            Reads::File => match &self.active_file {
                Some(path) => (Some(path.clone()), self.editor_text.clone()),
                None => {
                    self.error = Some("Open the file this plugin should read first.".into());
                    return;
                }
            },
            Reads::BuildOutput => (None, self.build_output.clone()),
            Reads::Serial => (None, self.serial.text()),
        };
        self.plugins.running = true;
        self.status = format!("{}…", command.title);
        let sender = self.message_tx.clone();
        self.handle.spawn_blocking(move || {
            let after = plugin.run(&command.id, &before);
            let _ = sender.send(AppMessage::Plugin(Answer {
                title: command.title,
                gives: command.gives,
                file,
                before,
                after: after.map_err(|error| error.to_string()),
            }));
        });
    }

    pub(crate) fn plugin_answered(&mut self, answer: Answer) {
        self.plugins.running = false;
        let after = match &answer.after {
            Ok(after) => after,
            Err(error) => {
                self.status = "Ready".into();
                self.error = Some(format!("{}: {error}.", answer.title));
                return;
            }
        };
        if answer.gives == Gives::Edit && *after == answer.before {
            self.status = format!("{}: nothing to change", answer.title);
            return;
        }
        self.status = "Ready".into();
        let hunks = match answer.gives {
            Gives::Edit => hunks(&answer.before, after),
            Gives::Text => Vec::new(),
        };
        self.plugins.shown = Some(Shown { answer, hunks });
    }

    /// Put a reviewed edit into the editor, where it can be undone.
    fn apply_plugin_edit(&mut self, answer: &Answer) {
        let Ok(after) = &answer.after else { return };
        if self.active_file != answer.file || self.editor_text != answer.before {
            self.error = Some("The file changed in the meantime. Run the command again.".into());
            return;
        }
        self.editor_text.clone_from(after);
        self.follow_edit(&answer.before);
        self.commit_editor_text();
        self.status = format!("{}: applied", answer.title);
    }

    pub(crate) fn show_plugin_answer(&mut self, ui: &mut Ui) {
        let Some(mut shown) = self.plugins.shown.take() else {
            return;
        };
        let (mut apply, mut done) = (false, false);
        let edit = shown.answer.gives == Gives::Edit;
        let title = shown.answer.title.clone();
        let height = (ui.ctx().content_rect().height() - 220.0).clamp(160.0, 460.0);
        let closed = dialog(
            ui,
            "plugin-answer",
            &title,
            640.0,
            &mut shown,
            |ui, shown| {
                let colors = app_palette(ui);
                if edit {
                    let (added, removed) = counts(&shown.hunks);
                    hint(
                        ui,
                        &format!("+{added} −{removed}. Nothing changes until you apply it."),
                    );
                    ui.add_space(SPACE_SM);
                }
                ScrollArea::both()
                    .max_height(height)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for hunk in shown.hunks.iter().take(60) {
                            crate::review::diff_lines(ui, &colors, hunk);
                            ui.add_space(SPACE_SM);
                        }
                        if shown.hunks.len() > 60 {
                            let more = shown.hunks.len() - 60;
                            hint(ui, &format!("{more} more changes are not shown."));
                        }
                        if let (false, Ok(text)) = (edit, &shown.answer.after) {
                            let most: String = text.chars().take(100_000).collect();
                            let text = RichText::new(most).monospace().size(TEXT_SMALL);
                            ui.add(Label::new(text).selectable(true).extend());
                        }
                    });
            },
            |ui, _| {
                if edit {
                    apply = text_button(ui, "Apply", ButtonKind::Primary, true).clicked();
                    done = text_button(ui, "Discard", ButtonKind::Secondary, true).clicked();
                } else {
                    done = text_button(ui, "Close", ButtonKind::Secondary, true).clicked();
                }
            },
        );
        if apply {
            self.apply_plugin_edit(&shown.answer);
        } else if !closed && !done {
            self.plugins.shown = Some(shown);
        }
    }

    pub(crate) fn show_plugins_dialog(&mut self, ui: &mut Ui) {
        let mut act = None;
        let (mut add, mut done) = (false, false);
        let height = (ui.ctx().content_rect().height() - 260.0).clamp(160.0, 460.0);
        let closed = dialog(
            ui,
            "plugins-dialog",
            "Plugins",
            640.0,
            self,
            |ui, app| {
                let colors = app_palette(ui);
                segmented(
                    ui,
                    &[(false, "Installed"), (true, "Discover")],
                    &mut app.plugins.discover,
                );
                ui.add_space(SPACE_SM);
                if app.plugins.discover {
                    app.show_plugin_catalog(ui, height);
                } else {
                    hint(
                        ui,
                        "Review what each plugin reads before allowing it to run.",
                    );
                    ui.add_space(SPACE_SM);
                    ScrollArea::vertical()
                        .max_height(height)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            if app.plugins.found.is_empty() {
                                hint(
                                    ui,
                                    "None added yet. A plugin is a folder with a plugin.toml.",
                                );
                            }
                            for (index, found) in app.plugins.found.iter().enumerate() {
                                ui.push_id(index, |ui| {
                                    inset(ui, |ui| match found {
                                        Ok(plugin) => {
                                            let allowed = app.allowed(plugin);
                                            plugin_row(ui, plugin, allowed, &mut act);
                                        }
                                        Err((path, error)) => {
                                            let name = path.file_name().unwrap_or_default();
                                            ui.label(
                                                RichText::new(name.to_string_lossy())
                                                    .font(semibold(TEXT_BODY))
                                                    .color(colors.text),
                                            );
                                            ui.label(
                                                RichText::new(error)
                                                    .size(TEXT_SMALL)
                                                    .color(colors.error),
                                            );
                                        }
                                    });
                                });
                                ui.add_space(SPACE_SM);
                            }
                        });
                }
                if !app.plugins.catalog_notice.is_empty() {
                    hint(ui, &app.plugins.catalog_notice);
                }
                if let Some(error) = &app.plugins.error {
                    ui.label(RichText::new(error).size(TEXT_SMALL).color(colors.error));
                }
            },
            |ui, _| {
                if text_button(ui, "Add from a folder…", ButtonKind::Primary, true).clicked() {
                    add = true;
                }
                if text_button(ui, "Done", ButtonKind::Secondary, true).clicked() {
                    done = true;
                }
            },
        );
        if let Some(act) = act.or(add.then_some(Act::Add)) {
            self.change_plugins(act);
        }
        if closed || done {
            self.plugins.open = false;
        }
    }

    fn show_plugin_catalog(&mut self, ui: &mut Ui, height: f32) {
        let mut fetch = false;
        let mut install = None;
        let colors = app_palette(ui);
        let idle = !self.plugins.fetching;
        ui.horizontal(|ui| {
            field(
                ui,
                &mut self.plugins.catalog_url,
                "Community catalog HTTPS URL",
                (ui.available_width() - 150.0).max(120.0),
            );
            fetch = text_button(
                ui,
                "Load catalog",
                ButtonKind::Secondary,
                idle && !self.plugins.catalog_url.trim().is_empty(),
            )
            .clicked();
        });
        ui.add_space(SPACE_SM);
        field(
            ui,
            &mut self.plugins.filter,
            "Filter by name or publisher",
            f32::INFINITY,
        );
        if self.plugins.fetching {
            ui.add_space(SPACE_SM);
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Downloading…");
            });
        }
        ui.add_space(SPACE_SM);
        let query = self.plugins.filter.trim().to_lowercase();
        ScrollArea::vertical()
            .id_salt("community-plugins")
            .max_height(height - 72.0)
            .show(ui, |ui| {
                let mut shown = false;
                for entry in &self.plugins.catalog {
                    if !format!("{} {} {}", entry.name, entry.publisher, entry.summary)
                        .to_lowercase()
                        .contains(&query)
                    {
                        continue;
                    }
                    shown = true;
                    ui.push_id(&entry.id, |ui| {
                        inset(ui, |ui| {
                            ui.label(
                                RichText::new(&entry.name)
                                    .font(semibold(TEXT_BODY))
                                    .color(colors.text),
                            );
                            hint(
                                ui,
                                &format!(
                                    "{} · {} · {}",
                                    entry.publisher,
                                    entry.version,
                                    entry.host()
                                ),
                            );
                            hint(ui, &entry.summary);
                            ui.add_space(SPACE_SM);
                            ui.horizontal(|ui| {
                                let installed = self
                                    .plugins
                                    .found
                                    .iter()
                                    .flatten()
                                    .any(|plugin| plugin.manifest.id == entry.id);
                                let label = if installed { "Installed" } else { "Install" };
                                if text_button(ui, label, ButtonKind::Primary, idle && !installed)
                                    .clicked()
                                {
                                    install = Some(entry.clone());
                                }
                                ui.hyperlink_to("Source", &entry.source);
                            });
                        });
                    });
                    ui.add_space(SPACE_SM);
                }
                if !shown {
                    hint(ui, "No plugins match the filter.");
                }
            });
        if fetch {
            self.fetch_plugin_catalog(ui.ctx().clone());
        } else if let Some(plugin) = install {
            self.install_plugin_listing(plugin, ui.ctx().clone());
        }
    }

    fn change_plugins(&mut self, act: Act) {
        self.plugins.error = None;
        let folder = self.plugin_folder();
        let allowed = &mut self.settings.allowed_plugins;
        let result = match act {
            Act::Allow(id, digest) => {
                allowed.insert(id, digest);
                Ok(())
            }
            Act::Stop(id) => {
                allowed.remove(&id);
                Ok(())
            }
            Act::Remove(plugin) => kiln_plugin::remove(&plugin, &folder).map(|()| {
                allowed.remove(&plugin.manifest.id);
            }),
            Act::Add => match rfd::FileDialog::new().pick_folder() {
                Some(from) => kiln_plugin::install(&from, &folder).map(drop),
                None => return,
            },
        };
        self.plugins.error = result.err().map(|error| error.to_string());
        self.persist_preferences();
        self.refresh_plugins();
    }
}

fn plugin_row(ui: &mut Ui, plugin: &Plugin, allowed: bool, act: &mut Option<Act>) {
    let colors = app_palette(ui);
    let about = &plugin.manifest;
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(&about.name)
                .font(semibold(TEXT_BODY))
                .color(colors.text),
        );
        ui.label(
            RichText::new(&about.version)
                .size(TEXT_SMALL)
                .color(colors.muted),
        );
    });
    if !about.description.is_empty() {
        hint(ui, &about.description);
    }
    for command in &about.commands {
        let mut what = command.reads.explain().to_owned();
        if command.gives == Gives::Edit || command.reads == Reads::Nothing {
            what = format!("{what}, {}", command.gives.explain());
        }
        ui.label(
            RichText::new(format!("{}: {what}", command.title))
                .size(TEXT_SMALL)
                .color(colors.text_secondary),
        );
    }
    ui.add_space(SPACE_SM);
    ui.horizontal(|ui| {
        if allowed {
            if text_button(ui, "Turn off", ButtonKind::Secondary, true).clicked() {
                *act = Some(Act::Stop(about.id.clone()));
            }
        } else if text_button(ui, "Allow", ButtonKind::Primary, true).clicked() {
            *act = Some(Act::Allow(about.id.clone(), plugin.digest.clone()));
        }
        if text_button(ui, "Remove", ButtonKind::Quiet, true).clicked() {
            *act = Some(Act::Remove(plugin.clone()));
        }
    });
}

#[cfg(test)]
impl KilnApp {
    /// Install the example that comes with the source, allowed or not.
    pub(crate) fn add_example_plugin(&mut self, allow: bool) {
        let from = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/plugins/tidy");
        let folder = self.plugin_folder();
        let plugin = kiln_plugin::install(std::path::Path::new(from), &folder).unwrap();
        if allow {
            let id = plugin.manifest.id.clone();
            self.settings.allowed_plugins.insert(id, plugin.digest);
        }
        self.refresh_plugins();
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use kiln_core::{Settings, SettingsStore};
    use tokio::runtime::Handle;

    use super::*;

    fn app(directory: &std::path::Path) -> KilnApp {
        KilnApp::new(
            &egui::Context::default(),
            Handle::current(),
            SettingsStore::new(directory.join("settings.toml")),
            Settings {
                check_for_updates: false,
                ..Settings::default()
            },
            None,
        )
    }

    #[tokio::test]
    async fn catalog_failure_can_be_retried() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = app(directory.path());
        let url = "https://example.com/catalog.json";
        let entry = plugin_catalog::starter_catalog().remove(0);
        app.plugins.catalog_url = url.into();

        app.plugin_catalog_event(CatalogEvent::Fetched(url.into(), Err("offline".into())));
        assert!(!app.plugins.fetching);
        assert_eq!(app.plugins.error.as_deref(), Some("offline"));

        app.plugin_catalog_event(CatalogEvent::Fetched(url.into(), Ok(vec![entry])));
        assert!(app.plugins.error.is_none());
        assert_eq!(app.plugins.catalog.len(), 1);
        assert_eq!(app.settings.plugin_catalog_url, url);
    }

    #[tokio::test]
    async fn permission_follows_allow_disable_and_remove() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = app(directory.path());
        app.add_example_plugin(false);
        assert!(app.plugin_commands().is_empty());
        let plugin = app.plugins.found[0].as_ref().unwrap().clone();
        let id = plugin.manifest.id.clone();
        let digest = plugin.digest.clone();

        app.change_plugins(Act::Allow(id.clone(), digest.clone()));
        assert_eq!(app.plugin_commands().len(), 2);
        app.change_plugins(Act::Stop(id.clone()));
        assert!(app.plugin_commands().is_empty());
        app.change_plugins(Act::Allow(id.clone(), digest));
        app.change_plugins(Act::Remove(plugin));
        assert!(app.plugin_commands().is_empty());
        assert!(!app.settings.allowed_plugins.contains_key(&id));
        assert!(!app.plugin_folder().join(&id).exists());
    }

    #[tokio::test]
    async fn failed_remove_keeps_the_existing_permission() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = app(directory.path());
        app.add_example_plugin(true);
        let plugin = app.plugins.found[0].as_ref().unwrap().clone();
        let id = plugin.manifest.id.clone();
        let digest = plugin.digest.clone();
        let module = app.plugin_folder().join(&id).join("plugin.wasm");
        fs::remove_file(&module).unwrap();
        fs::create_dir(&module).unwrap();

        app.change_plugins(Act::Remove(plugin));
        assert!(app.plugins.error.is_some());
        assert_eq!(app.settings.allowed_plugins.get(&id), Some(&digest));
    }

    #[tokio::test]
    async fn failed_catalog_install_preserves_files_and_permission() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = app(directory.path());
        app.add_example_plugin(true);
        let plugin = app.plugins.found[0].as_ref().unwrap().clone();
        let id = plugin.manifest.id.clone();
        let digest = plugin.digest.clone();
        let place = app.plugin_folder().join(&id);
        let manifest = place.join("plugin.toml");
        let module = place.join("plugin.wasm");
        let before = (fs::read(&manifest).unwrap(), fs::read(&module).unwrap());

        let manifest_text = String::from_utf8(
            include_bytes!("../../../examples/plugins/tidy/plugin.toml").to_vec(),
        )
        .unwrap()
        .replace("\r\n", "\n")
        .replace("version = \"1.0.0\"", "version = \"2.0.0\"");
        let changed = Plugin::from_files(
            manifest_text.into_bytes(),
            include_bytes!("../../../examples/plugins/tidy/plugin.wasm").to_vec(),
        )
        .unwrap();
        assert!(changed.install_new(&app.plugin_folder()).is_err());
        app.plugin_catalog_event(CatalogEvent::Installed(Err("already installed".into())));

        assert_eq!(
            before,
            (fs::read(manifest).unwrap(), fs::read(module).unwrap())
        );
        assert_eq!(app.settings.allowed_plugins.get(&id), Some(&digest));
        assert_eq!(app.plugin_commands().len(), 2);
    }
}
