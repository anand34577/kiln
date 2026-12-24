//! The assistant: its conversation, the composer, and the card that asks before
//! anything risky runs.

use egui::{
    text::LayoutJob, Align, CornerRadius, FontId, Frame, Label, Layout, Margin, RichText,
    ScrollArea, Stroke, TextEdit, TextFormat, Ui,
};
use kiln_agent::{AgentError, AgentMode, AgentRun, Exchange, Progress, ProviderClient, ToolEvent};
use kiln_mcp::Change;
use tokio::task::AbortHandle;

use crate::{
    app::{tail, AppMessage, KilnApp},
    components::{
        action_button, combo, empty_state, icon_button, inset, led, segmented, text_button,
        ButtonKind,
    },
    icons::Icon,
    panels::hint,
    theme::{
        palette, semibold, Palette, RADIUS_SM, SPACE_MD, SPACE_SM, SPACE_XS, TEXT_BODY, TEXT_META,
        TEXT_SMALL,
    },
    views::panel_header,
};

/// Earlier turns sent along with a new question.
const REMEMBERED_TURNS: usize = 8;

/// The models providers list, asked for in the background.
#[derive(Default)]
pub(crate) struct Models {
    pub by_provider: std::collections::HashMap<String, Vec<String>>,
    /// The provider whose list is being read.
    pub loading: Option<String>,
    pub error: Option<String>,
}

#[derive(Default)]
pub(crate) struct Assistant {
    pub turns: Vec<Turn>,
    /// A run that waits for an answer to its first pending call.
    pub paused: Option<AgentRun>,
    /// Edits that wait for the user to keep, apply or undo them.
    pub changes: Vec<Change>,
    /// Marks messages from a run that was stopped as out of date.
    run: u64,
    task: Option<AbortHandle>,
    /// The provider the current turn talks to.
    provider: String,
    /// What the user has agreed to send, and where, in this project.
    agreed: Vec<(String, AgentMode)>,
}

impl Assistant {
    /// A clean conversation, still able to recognise late messages.
    pub fn restarted(&self) -> Self {
        Self {
            run: self.run + 1,
            ..Default::default()
        }
    }
}

#[derive(Default)]
pub(crate) struct Turn {
    pub prompt: String,
    pub answer: String,
    pub events: Vec<ToolEvent>,
    pub error: Option<String>,
    /// Which provider and model answered, such as `Claude · claude-opus-5-5`.
    pub model: String,
}

enum Job {
    Ask {
        mode: AgentMode,
        history: Vec<Exchange>,
        prompt: String,
        context: String,
    },
    Continue {
        run: AgentRun,
        approved: bool,
    },
}

impl KilnApp {
    /// Send the prompt, after showing once per project what leaves the computer.
    fn request_agent(&mut self) {
        let agreed = (self.agent_provider.clone(), self.agent_mode);
        if self.assistant.agreed.contains(&agreed) {
            self.start_agent();
        } else {
            self.confirm_agent = true;
        }
    }

    pub(crate) fn agree_and_start_agent(&mut self) {
        self.assistant
            .agreed
            .push((self.agent_provider.clone(), self.agent_mode));
        self.start_agent();
    }

    fn start_agent(&mut self) {
        let prompt = self.agent_prompt.trim().to_owned();
        if prompt.is_empty() || self.assistant.paused.is_some() {
            return;
        }
        let history = self
            .assistant
            .turns
            .iter()
            .filter(|turn| turn.error.is_none())
            .map(|turn| Exchange {
                prompt: turn.prompt.clone(),
                answer: turn.answer.clone(),
            })
            .collect::<Vec<_>>();
        let history = history[history.len().saturating_sub(REMEMBERED_TURNS)..].to_vec();
        let provider = self.agent_provider.clone();
        let job = Job::Ask {
            mode: self.agent_mode,
            history,
            prompt: prompt.clone(),
            context: self.agent_context(),
        };
        let model = self.agent_label();
        if self.spawn_agent(self.agent_mode, provider, job) {
            self.agent_prompt.clear();
            self.assistant.turns.push(Turn {
                prompt,
                model,
                ..Default::default()
            });
        }
    }

    fn answer_approval(&mut self, approved: bool) {
        let Some(run) = self.assistant.paused.take() else {
            return;
        };
        let (mode, provider) = (run.mode, self.assistant.provider.clone());
        let job = Job::Continue {
            run: run.clone(),
            approved,
        };
        if !self.spawn_agent(mode, provider, job) {
            self.assistant.paused = Some(run);
        }
    }

    /// Returns false, with the reason on screen, when the run cannot start.
    fn spawn_agent(&mut self, mode: AgentMode, provider: String, job: Job) -> bool {
        let refusal = if self.agent_busy || self.packages.running || self.busy {
            Some("Wait for the current task to finish.")
        } else if self.agent.is_none() {
            Some("Open a project before using the assistant.")
        } else if mode == AgentMode::Agent && self.has_changes() {
            Some("Save your files before running Agent mode.")
        } else {
            None
        };
        if let Some(refusal) = refusal {
            self.error = Some(refusal.into());
            return false;
        }
        let Some(agent) = self.agent.clone() else {
            return false;
        };
        // Tool calls without arguments should build what the header shows.
        self.sync_target();
        self.assistant.run += 1;
        self.assistant.provider = provider.clone();
        let model = self.current_model_override(&provider);
        let id = self.assistant.run;
        let sender = self.message_tx.clone();
        let steps = sender.clone();
        let agent = agent.reporting(move |progress| {
            let _ = steps.send(AppMessage::AgentStep(id, progress));
        });
        self.agent_writing = mode == AgentMode::Agent;
        self.agent_busy = true;
        self.error = None;
        self.status = "Assistant is working…".into();
        let task = self.handle.spawn(async move {
            let provider = (!provider.is_empty()).then_some(provider);
            let result = match job {
                Job::Ask {
                    mode,
                    history,
                    prompt,
                    context,
                } => {
                    agent
                        .run(
                            provider.as_deref(),
                            model.as_deref(),
                            mode,
                            &history,
                            &prompt,
                            &context,
                        )
                        .await
                }
                Job::Continue { run, approved } => {
                    agent
                        .resume(provider.as_deref(), model.as_deref(), run, approved)
                        .await
                }
            };
            let result = result.map_err(|error: AgentError| error.to_string());
            let _ = sender.send(AppMessage::Agent(id, Box::new(result)));
        });
        self.assistant.task = Some(task.abort_handle());
        true
    }

    /// Stop waiting for the provider and stop any build the assistant started.
    /// Changes it already made stay, and undo covers them.
    pub(crate) fn stop_agent(&mut self) {
        if let Some(task) = self.assistant.task.take() {
            task.abort();
        }
        self.assistant.run += 1;
        if let Some(turn) = self.assistant.turns.last_mut() {
            turn.error = Some("Stopped. Changes made before this are kept.".into());
        }
        self.status = "Assistant stopped".into();
        self.agent_settled();
    }

    pub(crate) fn agent_step(&mut self, id: u64, progress: Progress) {
        if id != self.assistant.run {
            return;
        }
        let Some(turn) = self.assistant.turns.last_mut() else {
            return;
        };
        match progress {
            Progress::Reply => turn.answer.clear(),
            Progress::Text(text) => turn.answer.push_str(&text),
            Progress::Step(event) => turn.events.push(event),
        }
    }

    pub(crate) fn agent_finished(&mut self, id: u64, result: Result<AgentRun, String>) {
        if id != self.assistant.run {
            return;
        }
        self.assistant.task = None;
        let turn = self.assistant.turns.last_mut();
        match result {
            Ok(run) => {
                if let Some(turn) = turn {
                    turn.answer = run.content.clone();
                }
                self.status = "Assistant finished".into();
                if !run.pending.is_empty() {
                    self.status = "Assistant is waiting for you".into();
                    self.assistant_open = true;
                    self.assistant.paused = Some(run);
                }
            }
            Err(error) => {
                if let Some(turn) = turn {
                    turn.error = Some(error);
                }
                self.status = "Assistant request failed".into();
            }
        }
        self.agent_settled();
    }

    /// Bring the window up to date with what a run changed.
    fn agent_settled(&mut self) {
        let wrote = std::mem::take(&mut self.agent_writing);
        self.agent_busy = false;
        self.refresh_changes();
        self.sync_active_editor();
        self.refresh_files();
        if wrote {
            let events = self
                .assistant
                .turns
                .last()
                .map(|t| t.events.as_slice())
                .unwrap_or_default();
            let changed = events
                .iter()
                .any(|e| e.success && e.tool == "install_package");
            let board = events
                .iter()
                .rev()
                .find(|e| e.success && e.tool == "select_board")
                .and_then(|e| e.output.as_ref()?["target"]["id"].as_str())
                .map(str::to_owned);
            let port = events
                .iter()
                .rev()
                .find(|e| e.success && e.tool == "select_port")
                .and_then(|e| e.output.as_ref()?["port"].as_str())
                .map(str::to_owned);
            if changed {
                self.refresh_boards();
            }
            if let Some(id) = board {
                self.select_target(id);
            }
            if let Some(id) = port {
                self.select_port(id);
            }
            if let Some(build) = self.registry.as_ref().and_then(|r| r.last_build()) {
                self.show_build(build);
            }
        }
    }

    fn agent_context(&self) -> String {
        let mut context = String::new();
        if let Some(project) = &self.project {
            context.push_str(&format!(
                "Project: {} ({:?})\nBoard/environment: {} / {}\nPort: {}\n",
                project.name(),
                project.kind(),
                self.selected_board,
                self.selected_environment,
                self.selected_port
            ));
        }
        if let Some(path) = &self.active_file {
            context.push_str(&format!(
                "\nActive file: {}, caret on line {}\n{}",
                path.display(),
                self.cursor_line,
                self.editor_text
            ));
        }
        if let Some(build) = &self.last_build {
            context.push_str(&format!(
                "\nLast build success: {}\nDiagnostics: {:?}\nBuild output tail:\n{}\n",
                build.success,
                build.diagnostics,
                tail(&build.output, 4_000)
            ));
        }
        context.push_str(&format!(
            "\nSerial output tail:\n{}",
            tail(&self.serial.text(), 2_000)
        ));
        context
    }

    /// Open the assistant with a question ready to send.
    pub(crate) fn ask_assistant(&mut self, mode: AgentMode, prompt: impl Into<String>) {
        self.assistant_open = true;
        self.agent_mode = mode;
        self.agent_prompt = prompt.into();
        self.persist_preferences();
    }

    /// The model the user picked for the provider a run would use, if any.
    fn current_model_override(&self, provider: &str) -> Option<String> {
        let id = self.agent_config.provider_id(Some(provider))?.to_owned();
        self.settings
            .ai_models
            .get(&id)
            .filter(|model| !model.is_empty())
            .cloned()
    }

    /// Who would answer: the provider's name and the model in use.
    fn agent_label(&self) -> String {
        let Some(id) = self
            .agent_config
            .provider_id(Some(&self.agent_provider))
            .map(str::to_owned)
        else {
            return String::new();
        };
        let Some(provider) = self.agent_config.providers.iter().find(|p| p.id == id) else {
            return String::new();
        };
        let model = self
            .settings
            .ai_models
            .get(&id)
            .filter(|model| !model.is_empty())
            .unwrap_or(&provider.model);
        format!("{} · {}", provider.display_name(), model)
    }

    /// The whole conversation as Markdown, to paste anywhere.
    fn conversation_markdown(&self) -> String {
        let mut text = String::new();
        for turn in &self.assistant.turns {
            text.push_str(&format!("## {}\n\n", turn.prompt.trim()));
            for event in &turn.events {
                let outcome = if event.success { "ok" } else { "failed" };
                text.push_str(&format!(
                    "- `{}` {} ({outcome})\n",
                    event.tool,
                    event.subject.trim()
                ));
            }
            if !turn.answer.is_empty() {
                text.push_str(&format!("\n{}\n\n", turn.answer.trim()));
            }
            if let Some(error) = &turn.error {
                text.push_str(&format!("> Stopped: {error}\n\n"));
            }
        }
        text
    }

    /// Ask the current provider which models it offers.
    pub(crate) fn fetch_models(&mut self) {
        let Some(id) = self
            .agent_config
            .provider_id(Some(&self.agent_provider))
            .map(str::to_owned)
        else {
            return;
        };
        let Some(provider) = self
            .agent_config
            .providers
            .iter()
            .find(|provider| provider.id == id)
            .cloned()
        else {
            return;
        };
        self.models.loading = Some(id.clone());
        self.models.error = None;
        let sender = self.message_tx.clone();
        self.handle.spawn(async move {
            let found = match ProviderClient::connect(provider).await {
                Ok(client) => client.models().await,
                Err(error) => Err(error),
            }
            .map_err(|error: AgentError| error.to_string());
            let _ = sender.send(AppMessage::Models(id, found));
        });
    }

    /// A provider answered which models it offers. The form in the providers
    /// dialog has its own scope.
    pub(crate) fn models_found(&mut self, scope: &str, found: Result<Vec<String>, String>) {
        if scope == crate::providers::FORM_SCOPE {
            self.form_models_found(found);
            return;
        }
        self.models.loading = None;
        match found {
            Ok(models) => {
                self.models.by_provider.insert(scope.to_owned(), models);
                self.models.error = None;
                self.status = "Loaded the available models".into();
            }
            Err(error) => self.models.error = Some(error),
        }
    }

    /// The model a question goes to, with a picker for the models the
    /// provider lists. Choosing another model takes effect from the next
    /// question on.
    fn model_bar(&mut self, ui: &mut Ui) {
        let colors = palette(self.settings.theme);
        let Some(id) = self
            .agent_config
            .provider_id(Some(&self.agent_provider))
            .map(str::to_owned)
        else {
            return;
        };
        let Some(default_model) = self
            .agent_config
            .providers
            .iter()
            .find(|provider| provider.id == id)
            .map(|provider| provider.model.clone())
        else {
            return;
        };
        let chosen = self
            .settings
            .ai_models
            .get(&id)
            .cloned()
            .unwrap_or_else(|| default_model.clone());
        let known = self
            .models
            .by_provider
            .get(&id)
            .cloned()
            .unwrap_or_default();
        let loading = self.models.loading.as_deref() == Some(id.as_str());
        let mut changed = false;
        let mut fetch = false;
        Frame::new()
            .inner_margin(Margin::symmetric(SPACE_MD as i8, SPACE_XS as i8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = SPACE_XS;
                    ui.label(RichText::new("Model").size(TEXT_META).color(colors.muted));
                    let mut selection = chosen.clone();
                    let width = (ui.available_width() - 62.0).max(120.0);
                    combo("agent-model", "Model")
                        .width(width)
                        .selected_text(RichText::new(&chosen).font(FontId::monospace(TEXT_SMALL)))
                        .show_ui(ui, |ui| {
                            if !known.contains(&default_model) {
                                ui.selectable_value(
                                    &mut selection,
                                    default_model.clone(),
                                    format!("{default_model}  (provider default)"),
                                );
                            }
                            for model in &known {
                                ui.selectable_value(&mut selection, model.clone(), model.clone());
                            }
                        })
                        .response
                        .on_disabled_hover_text("Load models to pick another");
                    if selection != chosen {
                        if selection == default_model {
                            self.settings.ai_models.remove(&id);
                        } else {
                            self.settings.ai_models.insert(id.clone(), selection);
                        }
                        changed = true;
                    }
                    if icon_button(
                        ui,
                        Icon::Refresh,
                        false,
                        "Ask this provider which models it offers",
                    )
                    .clicked()
                    {
                        fetch = true;
                    }
                    if loading {
                        ui.add(egui::Spinner::new().size(12.0).color(colors.muted));
                    }
                });
                if let Some(error) = self.models.error.as_ref().filter(|_| !loading) {
                    ui.label(
                        RichText::new("Could not load the model list")
                            .size(TEXT_META)
                            .color(colors.muted),
                    )
                    .on_hover_text(error.clone());
                }
            });
        if changed {
            self.persist_preferences();
        }
        if fetch {
            self.fetch_models();
        }
    }

    pub(crate) fn agent_starters(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = SPACE_XS;
        Frame::new()
            .inner_margin(Margin::symmetric(SPACE_MD as i8, SPACE_SM as i8))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(SPACE_XS, SPACE_XS);
                    for (label, mode, prompt) in [
                        ("Explain", AgentMode::Ask, "Explain my sketch, its wiring and the first thing I should check."),
                        ("Review edits", AgentMode::Edit, "Review this project for timing and memory issues. Propose a small patch I can review."),
                        ("Build & fix", AgentMode::Agent, "Check setup, compile this project, fix any errors and compile again. Summarize changes and memory use."),
                        ("Diagnose", AgentMode::Ask, "Use debug_context to review the latest build, diagnostics and pin conflicts alongside the serial output in context. Distinguish observed evidence from hypotheses and suggest one check at a time."),
                        ("Debug AVR", AgentMode::Agent, "Compile for the selected AVR board, start debug_avr, run for 32000000 cycles, inspect serial and pins, and explain any unexpected behavior."),
                        ("Test", AgentMode::Agent, "Inspect the project and run its tests without uploading. For Arduino verify the build and test expected serial behavior on a supported AVR simulator. For PlatformIO list and build tests. Distinguish building from executing."),
                        ("Find a library", AgentMode::Ask, "Find relevant installed examples and recommend a library for this sketch. Explain any extra wiring."),
                    ] {
                        if text_button(ui, label, ButtonKind::Secondary, !self.agent_busy)
                            .clicked()
                        {
                            self.ask_assistant(mode, prompt);
                        }
                    }
                });
            });
    }
    pub(crate) fn show_agent(&mut self, ui: &mut Ui) {
        let colors = palette(self.settings.theme);
        ui.spacing_mut().item_spacing.y = 0.0;
        let providers = self.agent_config.providers.clone();
        panel_header(ui, "Assistant", |ui| {
            if icon_button(ui, Icon::Close, false, "Hide assistant  (Ctrl+Shift+A)").clicked() {
                self.assistant_open = false;
                self.persist_preferences();
            }
            if !self.assistant.turns.is_empty()
                && !self.agent_busy
                && icon_button(ui, Icon::Plus, false, "New conversation").clicked()
            {
                let agreed = std::mem::take(&mut self.assistant.agreed);
                self.assistant = self.assistant.restarted();
                self.assistant.agreed = agreed;
            }
            if !self.assistant.turns.is_empty()
                && icon_button(ui, Icon::Copy, false, "Copy the conversation as Markdown").clicked()
            {
                ui.ctx().copy_text(self.conversation_markdown());
                self.status = "Copied the conversation".into();
            }
            if !providers.is_empty()
                && !self.agent_busy
                && icon_button(ui, Icon::Settings, false, "AI providers and keys").clicked()
            {
                self.open_providers();
            }
            if providers.len() > 1 {
                let before = self.agent_provider.clone();
                let current = providers
                    .iter()
                    .find(|provider| provider.id == self.agent_provider)
                    .map_or("Default provider", |provider| provider.display_name());
                combo("agent-provider", "AI provider")
                    .selected_text(current)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut self.agent_provider,
                            String::new(),
                            "Default provider",
                        );
                        for provider in &providers {
                            ui.selectable_value(
                                &mut self.agent_provider,
                                provider.id.clone(),
                                provider.display_name(),
                            );
                        }
                    });
                if before != self.agent_provider {
                    self.persist_preferences();
                }
            }
        });
        if providers.is_empty() {
            self.show_agent_setup(ui);
            return;
        }
        self.model_bar(ui);
        egui::Panel::bottom("agent-composer")
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::new().inner_margin(Margin::same(SPACE_SM as i8)))
            .show(ui, |ui| self.show_composer(ui, &colors));
        self.show_conversation(ui, &colors);
    }

    fn show_agent_setup(&mut self, ui: &mut Ui) {
        let colors = palette(self.settings.theme);
        ScrollArea::vertical()
            .id_salt("agent-setup")
            .auto_shrink([false, false])
            .content_margin(Margin::symmetric(SPACE_MD as i8, SPACE_XS as i8))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.label(
                    RichText::new("Add a provider to start")
                        .font(semibold(TEXT_BODY))
                        .color(colors.text),
                );
                hint(
                    ui,
                    "Kiln works with Claude and any OpenAI-compatible service, including models on your own computer. Nothing is sent until you agree.",
                );
                ui.add_space(SPACE_XS);
                if text_button(ui, "Add provider", ButtonKind::Primary, true).clicked() {
                    self.open_providers();
                }
                if let Some(error) = &self.agent_config_error {
                    ui.label(RichText::new(error).size(TEXT_SMALL).color(colors.error));
                }
            });
    }

    fn show_composer(&mut self, ui: &mut Ui, colors: &Palette) {
        let waiting = self.assistant.paused.is_some();
        let ready = !self.agent_busy && !self.busy && !self.packages.running && !waiting;
        Frame::new()
            .fill(colors.sunken)
            .stroke(Stroke::new(1.0, colors.border_strong))
            .corner_radius(CornerRadius::same(RADIUS_SM + 1))
            .inner_margin(Margin::same(SPACE_SM as i8))
            .show(ui, |ui| {
                let prompt = ui.add(
                    TextEdit::multiline(&mut self.agent_prompt)
                        .hint_text(match self.agent_mode {
                            AgentMode::Ask => "Ask about this project",
                            AgentMode::Edit => "Describe a change",
                            AgentMode::Agent => "Describe a task to carry out",
                        })
                        .desired_rows(3)
                        .desired_width(f32::INFINITY)
                        .frame(Frame::NONE),
                );
                crate::components::name(ui, &prompt, "Message to the assistant");
                let shortcut = prompt.has_focus()
                    && ui.input_mut(|input| {
                        input.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter)
                    });
                ui.add_space(SPACE_SM);
                ui.horizontal(|ui| {
                    let modes = [AgentMode::Ask, AgentMode::Edit, AgentMode::Agent]
                        .map(|mode| (mode, mode.label()));
                    segmented(ui, &modes, &mut self.agent_mode);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if self.agent_busy {
                            let stop = Some(Icon::Stop);
                            if action_button(ui, "Stop", stop, ButtonKind::Secondary, true)
                                .clicked()
                            {
                                self.stop_agent();
                            }
                            return;
                        }
                        let can_send = ready && !self.agent_prompt.trim().is_empty();
                        let sent = action_button(
                            ui,
                            "Send",
                            Some(Icon::ArrowUp),
                            ButtonKind::Primary,
                            can_send,
                        )
                        .on_hover_text("Send  (Ctrl+Enter)")
                        .clicked();
                        if can_send && (sent || shortcut) {
                            self.request_agent();
                        }
                    });
                });
            });
        ui.add_space(SPACE_XS);
        hint(
            ui,
            match self.agent_mode {
                _ if waiting => "Answer the request above to continue.",
                AgentMode::Ask => "Reads the project to answer. Changes nothing.",
                AgentMode::Edit => "Suggests edits. You apply the ones you want.",
                AgentMode::Agent => "Edits files and builds. Asks before uploading or deleting.",
            },
        );
    }

    fn show_conversation(&mut self, ui: &mut Ui, colors: &Palette) {
        if self.assistant.turns.is_empty() && self.assistant.changes.is_empty() {
            self.agent_starters(ui);
            empty_state(
                ui,
                Icon::PanelRight,
                "Ask about your project",
                "It can look up your files, pins, memory use, the last build and recent serial output.",
                None,
            );
            return;
        }
        let mut insert = None;
        let mut answer = None;
        let mut verdict = None;
        ScrollArea::vertical()
            .id_salt("agent-conversation")
            .stick_to_bottom(true)
            .auto_shrink([false, false])
            .content_margin(Margin::symmetric(SPACE_MD as i8, SPACE_XS as i8))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                let last = self.assistant.turns.len().saturating_sub(1);
                for (index, turn) in self.assistant.turns.iter().enumerate() {
                    Frame::new()
                        .fill(colors.surface_active)
                        .corner_radius(CornerRadius::same(RADIUS_SM))
                        .inner_margin(Margin::symmetric(10, 7))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.add(
                                Label::new(RichText::new(&turn.prompt).color(colors.text))
                                    .wrap()
                                    .selectable(true),
                            );
                        });
                    for event in &turn.events {
                        step(ui, colors, event);
                    }
                    ui.push_id(("answer", index), |ui| {
                        insert = insert.take().or(markdown(ui, colors, &turn.answer));
                    });
                    if let Some(error) = &turn.error {
                        ui.add(
                            Label::new(RichText::new(error).size(TEXT_SMALL).color(colors.error))
                                .wrap()
                                .selectable(true),
                        );
                    }
                    if index == last && self.agent_busy {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(13.0).color(colors.accent));
                            hint(ui, "Working…");
                        });
                    } else if !turn.answer.is_empty() {
                        ui.horizontal(|ui| {
                            if !turn.model.is_empty() {
                                ui.label(
                                    RichText::new(&turn.model)
                                        .font(FontId::monospace(TEXT_META))
                                        .color(colors.muted),
                                )
                                .on_hover_text("The provider and model that answered");
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if text_button(ui, "Copy answer", ButtonKind::Quiet, true).clicked()
                                {
                                    ui.ctx().copy_text(turn.answer.clone());
                                }
                            });
                        });
                    }
                    ui.add_space(SPACE_SM);
                }
                verdict = crate::review::card(
                    ui,
                    colors,
                    &self.assistant.changes,
                    !self.agent_busy && !self.busy,
                );
                if self.assistant.paused.is_some() {
                    answer = self.approval_card(ui, colors);
                }
            });
        if let Some(choice) = verdict {
            self.settle_change(choice);
        }
        if let Some(code) = insert {
            self.insert_text(&code);
        }
        if let Some(approved) = answer {
            self.answer_approval(approved);
        }
    }

    /// Where an upload would really go: what the call names, or the header.
    fn upload_summary(&self, arguments: &serde_json::Value) -> String {
        let given = |keys: &[&str]| {
            let found = keys.iter().find_map(|key| arguments.get(key)?.as_str());
            found.map(str::to_owned)
        };
        let board = given(&["fqbn", "environment"]).unwrap_or_else(|| {
            self.current_target()
                .map_or_else(|error| error, |target| target.name)
        });
        let board = crate::views::board_label(&self.boards, &board);
        let port = given(&["port"])
            .or_else(|| (!self.selected_port.is_empty()).then(|| self.selected_port.clone()));
        if let Some(files) = arguments["files"].as_array() {
            return format!(
                "Replace {} files on {}. Check the paths and hashes below. main.py is installed last.",
                files.len(),
                port.unwrap_or_default()
            );
        }
        match port {
            Some(port) => format!(
                "Kiln will build {} and replace the program on {board} ({port}).",
                self.project
                    .as_ref()
                    .map_or_else(|| "the project".into(), kiln_project::Project::name)
            ),
            None => format!("Kiln will build for {board}, but no port is chosen."),
        }
    }

    /// What a call that needs a decision would do, in words for the user. The
    /// tool descriptions are written for the model and are never shown here.
    fn approval_text(&self, tool: &str, arguments: &serde_json::Value) -> (String, String) {
        let given = |key: &str| arguments[key].as_str().unwrap_or_default().to_owned();
        let port = || match given("port") {
            port if port.is_empty() => "the connected board".to_owned(),
            port => port,
        };
        let (question, meaning) = match tool {
            "upload" => ("Upload to the board?", self.upload_summary(arguments)),
            "restore_release" => (
                "Put an earlier version on the board?",
                format!(
                    "This replaces the program on {} with the saved release in {}.",
                    port(),
                    given("path")
                ),
            ),
            "serial_write" => (
                "Send this to the board?",
                format!("The text below goes to {} exactly as shown.", port()),
            ),
            "delete_file" => (
                "Delete this file?",
                format!("{} is removed from the project folder.", given("path")),
            ),
            "install_package" => (
                "Install this package?",
                format!(
                    "Kiln will download {} and add it to your Arduino tools. Packages can contain programs that run during a build.",
                    given("name")
                ),
            ),
            "test_project" => (
                "Run the project's tests?",
                "This builds and runs the tests in this project. Tests set up for a real board replace the program on it.".into(),
            ),
            "write_file" | "create_file" | "edit_file" => (
                "Change a build settings file?",
                format!(
                    "{} decides which programs run when you build. Allow this only if you understand the change.",
                    given("path")
                ),
            ),
            other => {
                return (
                    format!("Allow {}?", other.replace('_', " ")),
                    "The assistant needs your permission for this step.".into(),
                )
            }
        };
        (question.into(), meaning)
    }

    /// The exact call the assistant wants to make, and the two answers to it.
    fn approval_card(&self, ui: &mut Ui, colors: &Palette) -> Option<bool> {
        let call = self.assistant.paused.as_ref()?.pending.first()?;
        let (question, meaning) = self.approval_text(&call.name, &call.arguments);
        let mut answer = None;
        Frame::new()
            .fill(colors.overlay)
            .stroke(Stroke::new(1.0, colors.warning))
            .corner_radius(CornerRadius::same(RADIUS_SM))
            .inner_margin(Margin::same(SPACE_MD as i8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(question)
                        .font(semibold(TEXT_BODY))
                        .color(colors.text),
                );
                ui.label(
                    RichText::new(meaning)
                        .size(TEXT_SMALL)
                        .color(colors.text_secondary),
                );
                ui.add_space(SPACE_XS);
                hint(ui, "The exact request:");
                let arguments = match &call.arguments {
                    serde_json::Value::Object(map) if map.is_empty() => String::new(),
                    arguments => serde_json::to_string_pretty(arguments).unwrap_or_default(),
                };
                inset(ui, |ui| {
                    ScrollArea::vertical()
                        .id_salt("approval-arguments")
                        .max_height(180.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.add(
                                Label::new(
                                    RichText::new(format!("{} {arguments}", call.name))
                                        .font(FontId::monospace(TEXT_SMALL))
                                        .color(colors.text),
                                )
                                .wrap()
                                .selectable(true),
                            );
                        });
                });
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = SPACE_SM;
                    let idle = !self.busy && !self.packages.running;
                    if text_button(ui, "Allow once", ButtonKind::Primary, idle).clicked() {
                        answer = Some(true);
                    }
                    if text_button(ui, "Don't allow", ButtonKind::Secondary, idle).clicked() {
                        answer = Some(false);
                    }
                });
            });
        answer
    }
}

/// One tool call: what it was, what it was about, and why it failed if it did.
fn step(ui: &mut Ui, colors: &Palette, event: &ToolEvent) {
    let tone = if event.success {
        colors.success
    } else {
        colors.error
    };
    let size = egui::vec2(ui.available_width(), 18.0);
    let row = ui
        .allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            led(ui, tone);
            ui.label(
                RichText::new(event.tool.replace('_', " "))
                    .size(TEXT_SMALL)
                    .color(colors.text_secondary),
            );
            ui.add(
                Label::new(
                    RichText::new(&event.subject)
                        .font(FontId::monospace(TEXT_META))
                        .color(colors.muted),
                )
                .truncate(),
            );
        })
        .response;
    if let Some(error) = &event.error {
        row.on_hover_text(error);
        ui.add(Label::new(RichText::new(error).size(TEXT_SMALL).color(colors.muted)).wrap());
    } else if let Some(output) = &event.output {
        let mut text = output.to_string();
        if let Some((end, _)) = text.char_indices().nth(600) {
            text.truncate(end);
            text.push('…');
        }
        row.on_hover_text(text);
    }
}

/// The parts of Markdown models really use: code blocks, headings, lists, bold
/// and inline code. Returns code the user wants in the open file.
fn markdown(ui: &mut Ui, colors: &Palette, text: &str) -> Option<String> {
    let mut insert = None;
    for (index, part) in text.split("```").enumerate() {
        if index % 2 == 0 {
            for block in part.split("\n\n").filter(|block| !block.trim().is_empty()) {
                let mut job = LayoutJob::default();
                for (number, line) in block.trim_matches('\n').lines().enumerate() {
                    if number > 0 {
                        job.append("\n", 0.0, TextFormat::default());
                    }
                    styled_line(&mut job, colors, line);
                }
                ui.add(Label::new(job).wrap().selectable(true));
            }
            continue;
        }
        // The first line of a fence names the language.
        let code = part.split_once('\n').map_or(part, |(_, code)| code);
        ui.push_id(index, |ui| {
            inset(ui, |ui| {
                ScrollArea::horizontal()
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.add(
                            Label::new(
                                RichText::new(code.trim_end())
                                    .font(FontId::monospace(TEXT_SMALL))
                                    .color(colors.text),
                            )
                            .extend()
                            .selectable(true),
                        );
                    });
                ui.horizontal(|ui| {
                    if text_button(ui, "Insert at caret", ButtonKind::Quiet, true).clicked() {
                        insert = Some(code.to_owned());
                    }
                    if text_button(ui, "Copy", ButtonKind::Quiet, true).clicked() {
                        ui.ctx().copy_text(code.to_owned());
                    }
                });
            });
        });
    }
    insert
}

fn styled_line(job: &mut LayoutJob, colors: &Palette, line: &str) {
    let format = |font, color| TextFormat::simple(font, color);
    let plain = format(FontId::proportional(TEXT_BODY), colors.text);
    let strong = format(semibold(TEXT_BODY), colors.text);
    let code = format(FontId::monospace(TEXT_SMALL), colors.secondary);
    let heading = line.trim_start_matches('#');
    if heading.len() < line.len() && heading.starts_with(' ') {
        job.append(heading.trim(), 0.0, strong);
        return;
    }
    let indent = line.len() - line.trim_start().len();
    let mut rest = line.to_owned();
    if let Some(item) = ["- ", "* "]
        .iter()
        .find_map(|mark| line.trim_start().strip_prefix(mark))
    {
        rest = format!("{}•  {item}", " ".repeat(indent));
    }
    for (text, style) in spans(&rest) {
        let style = match style {
            Style::Plain => plain.clone(),
            Style::Strong => strong.clone(),
            Style::Code => code.clone(),
        };
        job.append(text, 0.0, style);
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Style {
    Plain,
    Strong,
    Code,
}

/// Split a line at `code` and **bold**. An unmatched mark stays as typed.
fn spans(line: &str) -> Vec<(&str, Style)> {
    let mut found = Vec::new();
    let mut rest = line;
    let mut from = 0;
    while let Some(at) = rest[from..].find(['`', '*']).map(|at| at + from) {
        let (mark, style) = if rest[at..].starts_with('`') {
            ("`", Style::Code)
        } else if rest[at..].starts_with("**") {
            ("**", Style::Strong)
        } else {
            from = at + 1;
            continue;
        };
        let inner = at + mark.len();
        let Some(length) = rest[inner..].find(mark).filter(|length| *length > 0) else {
            from = inner;
            continue;
        };
        if at > 0 {
            found.push((&rest[..at], Style::Plain));
        }
        found.push((&rest[inner..inner + length], style));
        rest = &rest[inner + length + mark.len()..];
        from = 0;
    }
    if !rest.is_empty() {
        found.push((rest, Style::Plain));
    }
    found
}

#[test]
fn inline_marks_become_styles_and_stray_ones_stay() {
    use Style::{Code, Plain, Strong};
    assert_eq!(
        spans("Set `a*b` to **two** now"),
        [
            ("Set ", Plain),
            ("a*b", Code),
            (" to ", Plain),
            ("two", Strong),
            (" now", Plain)
        ]
    );
    assert_eq!(spans("2 * 3 `open"), [("2 * 3 `open", Plain)]);
    assert_eq!(spans("**"), [("**", Plain)]);
    assert!(spans("").is_empty());
}
