//! The AI providers dialog: which services the assistant can use, and their
//! keys. Keys live in the system keychain and are never written to a file.

use std::collections::HashMap;

use egui::{FontId, RichText, TextEdit, Ui};
use kiln_agent::{keychain, AgentConfig, ProviderClient, ProviderConfig, ProviderKind};

use crate::{
    app::{AppMessage, KilnApp},
    components::{app_palette, field, inset, segmented, text_button, ButtonKind},
    dialogs::dialog,
    panels::hint,
    theme::{semibold, SPACE_MD, SPACE_SM, SPACE_XS, TEXT_BODY, TEXT_META, TEXT_SMALL},
};

/// The scope key for a model list asked about the form, before it is a saved
/// provider. `\0` cannot appear in a provider id.
pub(crate) const FORM_SCOPE: &str = "\0form";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Preset {
    #[default]
    Claude,
    Compatible,
    Local,
}

/// Where a provider's key comes from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum KeySource {
    Environment,
    Keychain,
    None,
}

#[derive(Default)]
pub(crate) struct Providers {
    pub open: bool,
    preset: Preset,
    name: String,
    address: String,
    model: String,
    key: String,
    /// The provider whose key is being typed.
    changing: Option<String>,
    new_key: String,
    sources: HashMap<String, KeySource>,
    working: bool,
    error: Option<String>,
    /// Model IDs the address in the form offers, once they were loaded.
    form_models: Vec<String>,
    pub models_loading: bool,
}

pub(crate) struct KeysChecked {
    pub sources: HashMap<String, KeySource>,
    pub error: Option<String>,
}

enum KeyJob {
    Store(ProviderConfig, String),
    Remove(ProviderConfig),
}

impl Providers {
    fn choose(&mut self, preset: Preset) {
        self.preset = preset;
        let (name, address, model) = match preset {
            Preset::Claude => ("Claude", "https://api.anthropic.com", "claude-opus-5-5"),
            Preset::Compatible => ("", "https://", ""),
            Preset::Local => ("Local model", "http://localhost:11434/v1", ""),
        };
        self.name = name.into();
        self.address = address.into();
        self.model = model.into();
        self.key.clear();
    }

    fn config(&self, taken: &[ProviderConfig]) -> ProviderConfig {
        let mut id: String = self
            .name
            .to_lowercase()
            .split(|character: char| !character.is_ascii_alphanumeric())
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("-");
        if id.is_empty() {
            id = "provider".into();
        }
        let base = id.clone();
        let mut number = 2;
        while taken.iter().any(|provider| provider.id == id) {
            id = format!("{base}-{number}");
            number += 1;
        }
        let address = self.address.trim().trim_end_matches('/').to_owned();
        ProviderConfig {
            id,
            name: Some(self.name.trim().to_owned()),
            kind: match self.preset {
                Preset::Claude => ProviderKind::Anthropic,
                _ => ProviderKind::OpenAiCompatible,
            },
            base_url: address,
            model: self.model.trim().to_owned(),
            context_window: match self.preset {
                Preset::Claude => 200_000,
                Preset::Compatible => 128_000,
                Preset::Local => 32_768,
            },
            ..Default::default()
        }
    }
}

/// A masked field for a secret.
fn secret(ui: &mut Ui, text: &mut String, hint: &str, width: f32) -> egui::Response {
    let colors = app_palette(ui);
    ui.scope(|ui| {
        ui.visuals_mut().widgets.inactive.bg_stroke = egui::Stroke::new(1.0, colors.border_strong);
        ui.add(
            TextEdit::singleline(text)
                .password(true)
                .hint_text(RichText::new(hint).color(colors.muted))
                .desired_width(width)
                .min_size(egui::vec2(0.0, 26.0))
                .margin(egui::Margin::symmetric(10, 4))
                .align(egui::Align2::LEFT_CENTER)
                .font(FontId::proportional(TEXT_SMALL + 0.5)),
        )
    })
    .inner
}

fn labelled(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    let colors = app_palette(ui);
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(84.0, 26.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_min_width(84.0);
                ui.label(RichText::new(label).size(TEXT_SMALL).color(colors.text));
            },
        );
        add(ui);
    });
    ui.add_space(SPACE_XS);
}

impl KilnApp {
    pub(crate) fn open_providers(&mut self) {
        self.reload_agent_config();
        self.providers = Providers {
            open: true,
            ..Default::default()
        };
        self.providers.choose(Preset::Claude);
        self.check_keys(None);
    }

    /// Run a keychain job if there is one, then see which keys exist. The
    /// system may stop to ask for permission, so this never runs on the
    /// interface thread.
    fn check_keys(&mut self, job: Option<KeyJob>) {
        self.providers.working = true;
        let providers = self.agent_config.providers.clone();
        let sender = self.message_tx.clone();
        self.handle.spawn_blocking(move || {
            let done = match job {
                Some(KeyJob::Store(provider, key)) => keychain::store(&provider, &key),
                Some(KeyJob::Remove(provider)) => keychain::remove(&provider),
                None => Ok(()),
            };
            let sources = providers
                .iter()
                .map(|provider| {
                    let source = if provider.environment_key().is_some() {
                        KeySource::Environment
                    } else if keychain::read(provider).is_some() {
                        KeySource::Keychain
                    } else {
                        KeySource::None
                    };
                    (provider.id.clone(), source)
                })
                .collect();
            let _ = sender.send(AppMessage::Keys(KeysChecked {
                sources,
                error: done.err().map(|error| error.to_string()),
            }));
        });
    }

    pub(crate) fn keys_checked(&mut self, checked: KeysChecked) {
        self.providers.working = false;
        self.providers.sources = checked.sources;
        if checked.error.is_some() {
            self.providers.error = checked.error;
        }
    }

    fn add_provider(&mut self) {
        let provider = self.providers.config(&self.agent_config.providers);
        let key = std::mem::take(&mut self.providers.key);
        if !key.trim().is_empty() && !provider.is_private() {
            self.providers.error = Some(
                "This address uses plain http, so the key would cross the network unprotected. Use https."
                    .into(),
            );
            return;
        }
        match AgentConfig::append(&self.agent_config_path, &provider) {
            Ok(_) => {
                self.reload_agent_config();
                self.status = format!("Added {}", provider.display_name());
                self.agent_provider = provider.id.clone();
                self.settings.ai_provider = provider.id.clone();
                self.assistant_open = true;
                if let Some(backup) = &mut self.settings_backup {
                    backup.ai_provider = provider.id.clone();
                    backup.assistant_open = true;
                    if let Err(error) = self.settings_store.save(backup) {
                        tracing::warn!(%error, "could not save the selected AI provider");
                    }
                } else {
                    self.persist_preferences();
                }
                let preset = self.providers.preset;
                self.providers.choose(preset);
                self.providers.error = None;
                self.check_keys((!key.trim().is_empty()).then_some(KeyJob::Store(provider, key)));
            }
            Err(error) => self.providers.error = Some(error.to_string()),
        }
    }

    /// Ask the address in the form which models it offers, with the key typed
    /// so far. Nothing is saved; the picker that answers fills the Model field.
    fn fetch_form_models(&mut self) {
        let address = self
            .providers
            .address
            .trim()
            .trim_end_matches('/')
            .to_owned();
        let kind = match self.providers.preset {
            Preset::Claude => ProviderKind::Anthropic,
            _ => ProviderKind::OpenAiCompatible,
        };
        let key = self.providers.key.trim().to_owned();
        let config = ProviderConfig {
            id: FORM_SCOPE.into(),
            kind,
            base_url: address,
            // Only there to pass validation; listing does not use a model.
            model: "list-models".into(),
            context_window: 1,
            ..Default::default()
        };
        if !config.is_private() && !key.is_empty() {
            self.providers.error = Some(
                "This address uses plain http, so the key would cross the network unprotected. Use https."
                    .into(),
            );
            return;
        }
        self.providers.models_loading = true;
        self.providers.error = None;
        let sender = self.message_tx.clone();
        self.handle.spawn(async move {
            let key = (!key.is_empty()).then_some(key);
            let found = match ProviderClient::with_key(config, key).await {
                Ok(client) => client.models().await,
                Err(error) => Err(error),
            }
            .map_err(|error: kiln_agent::AgentError| error.to_string());
            let _ = sender.send(AppMessage::Models(FORM_SCOPE.into(), found));
        });
    }

    pub(crate) fn form_models_found(&mut self, found: Result<Vec<String>, String>) {
        self.providers.models_loading = false;
        match found {
            Ok(models) => self.providers.form_models = models,
            Err(error) => self.providers.error = Some(error),
        }
    }

    pub(crate) fn show_providers_dialog(&mut self, ui: &mut Ui) {
        let mut done = false;
        let mut add = false;
        let mut load = false;
        let mut job = None;
        let closed = dialog(
            ui,
            "providers-dialog",
            "AI providers",
            520.0,
            self,
            |ui, app| {
                let colors = app_palette(ui);
                let working = app.providers.working;
                for provider in app.agent_config.providers.clone() {
                    ui.push_id(&provider.id, |ui| {
                        inset(ui, |ui| {
                            let form = &mut app.providers;
                            let source = form.sources.get(&provider.id).copied();
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(provider.display_name())
                                        .font(semibold(TEXT_BODY))
                                        .color(colors.text),
                                );
                                ui.label(
                                    RichText::new(&provider.model)
                                        .font(FontId::monospace(TEXT_META))
                                        .color(colors.muted),
                                );
                            });
                            ui.horizontal(|ui| {
                                hint(
                                    ui,
                                    match source {
                                        Some(KeySource::Environment) => "Key from the environment",
                                        Some(KeySource::Keychain) => "Key in the system keychain",
                                        Some(KeySource::None) => "No key",
                                        None => "Checking for a key…",
                                    },
                                );
                                if form.changing.as_ref() != Some(&provider.id)
                                    && source != Some(KeySource::Environment)
                                    && text_button(ui, "Set key", ButtonKind::Quiet, !working)
                                        .clicked()
                                {
                                    form.changing = Some(provider.id.clone());
                                    form.new_key.clear();
                                }
                                if source == Some(KeySource::Keychain)
                                    && text_button(ui, "Remove key", ButtonKind::Quiet, !working)
                                        .clicked()
                                {
                                    job = Some(KeyJob::Remove(provider.clone()));
                                }
                            });
                            if form.changing.as_ref() == Some(&provider.id) {
                                ui.horizontal(|ui| {
                                    let width = ui.available_width() - 150.0;
                                    secret(ui, &mut form.new_key, "Paste the key", width);
                                    let filled = !form.new_key.trim().is_empty() && !working;
                                    if text_button(ui, "Save", ButtonKind::Primary, filled)
                                        .clicked()
                                    {
                                        let key = std::mem::take(&mut form.new_key);
                                        job = Some(KeyJob::Store(provider.clone(), key));
                                        form.changing = None;
                                    }
                                    if text_button(ui, "Cancel", ButtonKind::Quiet, true).clicked()
                                    {
                                        form.new_key.clear();
                                        form.changing = None;
                                    }
                                });
                            }
                        });
                    });
                    ui.add_space(SPACE_SM);
                }
                if !app.agent_config.providers.is_empty() {
                    ui.add_space(SPACE_SM);
                    ui.label(
                        RichText::new("Add another")
                            .font(semibold(TEXT_BODY))
                            .color(colors.text),
                    );
                }
                let form = &mut app.providers;
                let mut preset = form.preset;
                let options = [
                    (Preset::Claude, "Claude"),
                    (Preset::Compatible, "OpenAI-compatible"),
                    (Preset::Local, "On this computer"),
                ];
                if segmented(ui, &options, &mut preset) {
                    form.choose(preset);
                }
                ui.add_space(SPACE_SM);
                labelled(ui, "Name", |ui| {
                    field(ui, &mut form.name, "Shown in the assistant", f32::INFINITY);
                });
                labelled(ui, "Address", |ui| {
                    field(ui, &mut form.address, "https://…/v1", f32::INFINITY);
                });
                labelled(ui, "Model", |ui| {
                    ui.spacing_mut().item_spacing.x = SPACE_XS;
                    let width = ui.available_width() - 108.0;
                    field(ui, &mut form.model, "Model ID", width.max(80.0));
                    let address_ready = form.address.len() > "https://".len();
                    if text_button(
                        ui,
                        "Load models",
                        ButtonKind::Quiet,
                        !form.models_loading && address_ready,
                    )
                    .on_hover_text("Ask this address which models it offers, then pick one")
                    .clicked()
                    {
                        load = true;
                    }
                    if form.models_loading {
                        ui.add(egui::Spinner::new().size(12.0).color(colors.muted));
                    }
                    if !form.form_models.is_empty() {
                        let mut chosen = form.model.trim().to_owned();
                        let current = if chosen.is_empty() {
                            "Pick a model".to_owned()
                        } else {
                            chosen.clone()
                        };
                        crate::components::combo("form-models")
                            .selected_text(current)
                            .width(ui.available_width())
                            .show_ui(ui, |ui| {
                                for model in &form.form_models {
                                    if ui.selectable_label(*model == chosen, model).clicked() {
                                        chosen = model.clone();
                                    }
                                }
                            });
                        form.model = chosen;
                    }
                });
                labelled(ui, "API key", |ui| {
                    let example = match form.preset {
                        Preset::Local => "Usually not needed",
                        _ => "Saved in the system keychain",
                    };
                    secret(ui, &mut form.key, example, f32::INFINITY);
                });
                hint(
                    ui,
                    &format!(
                        "Providers are kept in {}. Keys are not.",
                        app.agent_config_path.display()
                    ),
                );
                if let Some(error) = form.error.as_ref().or(app.agent_config_error.as_ref()) {
                    ui.add_space(SPACE_MD);
                    ui.label(RichText::new(error).size(TEXT_SMALL).color(colors.error));
                }
            },
            |ui, app| {
                let form = &app.providers;
                let ready = !form.working
                    && !form.name.trim().is_empty()
                    && !form.model.trim().is_empty()
                    && form.address.len() > "https://".len();
                if text_button(ui, "Add provider", ButtonKind::Primary, ready).clicked() {
                    add = true;
                }
                if text_button(ui, "Done", ButtonKind::Secondary, !form.working).clicked() {
                    done = true;
                }
            },
        );
        if job.is_some() {
            self.providers.error = None;
            self.check_keys(job);
        }
        if load {
            self.fetch_form_models();
        }
        if add {
            self.add_provider();
        }
        if closed || done {
            // Drops anything typed into the key fields.
            self.providers = Providers::default();
        }
    }
}

#[test]
fn ids_come_from_the_name_and_never_clash() {
    let mut form = Providers::default();
    form.choose(Preset::Claude);
    let first = form.config(&[]);
    assert_eq!(first.id, "claude");
    first.validate().unwrap();
    assert_eq!(form.config(&[first]).id, "claude-2");
    form.name = "Über (lab)".into();
    assert_eq!(form.config(&[]).id, "ber-lab");
}
