//! The code editor: file tabs, find and replace, and the text view itself.

use std::{borrow::Cow, ops::Range, path::PathBuf};

use egui::{
    pos2, text::CCursor, text::CCursorRange, vec2, Align, Align2, Color32, CornerRadius, FontId,
    Frame, Key, Layout, Margin, Modifiers, Rect, RichText, ScrollArea, Sense, Shape, Stroke,
    TextEdit, Ui, Vec2,
};

use kiln_project::diff::LineChange;

use crate::{
    app::KilnApp,
    completion::{self, Candidate},
    components::{
        empty_state, field, icon_button, icon_button_enabled, measure, text_at, text_button,
        ButtonKind,
    },
    icons::{self, Icon},
    insight::{severity_tone, Mark},
    theme::{
        palette, syntax_colors, Palette, RADIUS_MD, RADIUS_XS, SPACE_SM, STRIP_HEIGHT, TEXT_BODY,
        TEXT_META, TEXT_SMALL,
    },
    views::{file_mark, slashed},
};

/// One level of indentation, as the Arduino formatter writes it.
const INDENT: &str = "  ";

#[derive(Default)]
pub(crate) struct Find {
    visible: bool,
    focus: bool,
    query: String,
    replacement: String,
    match_case: bool,
    index: usize,
    selection: Option<(usize, usize)>,
    /// Text marked in the editor, offered as the query when the bar opens.
    marked: String,
}

impl Find {
    pub fn open(&mut self) {
        self.visible = true;
        self.focus = true;
        if !self.marked.is_empty() {
            self.query = std::mem::take(&mut self.marked);
            self.index = 0;
        }
    }

    /// The text marked in the editor, if it fits on one line.
    pub fn marked(&self) -> Option<&str> {
        (!self.marked.trim().is_empty()).then_some(self.marked.as_str())
    }

    #[cfg(test)]
    pub fn search_for(&mut self, query: &str, replacement: &str) {
        self.query = query.into();
        self.replacement = replacement.into();
    }

    /// Start over in a different document, keeping the query.
    pub fn reset_match(&mut self) {
        self.index = 0;
        self.selection = None;
    }

    /// Every match as a range of character positions.
    fn matches(&self, text: &str) -> Vec<(usize, usize)> {
        if self.query.is_empty() {
            return Vec::new();
        }
        // ASCII case folding keeps byte offsets aligned with the source.
        let fold = |value: &'_ str| -> String { value.to_ascii_lowercase() };
        let (haystack, needle) = if self.match_case {
            (Cow::Borrowed(text), self.query.clone())
        } else {
            (Cow::Owned(fold(text)), fold(&self.query))
        };
        let length = needle.chars().count();
        let (mut byte, mut character) = (0, 0);
        haystack
            .match_indices(&needle)
            .map(|(start, _)| {
                character += haystack[byte..start].chars().count();
                byte = start;
                (character, character + length)
            })
            .collect()
    }

    fn select(&mut self, text: &str) {
        self.selection = self.matches(text).get(self.index).copied();
    }

    fn step(&mut self, text: &str, count: usize, backwards: bool) {
        if count == 0 {
            return;
        }
        let step = if backwards { count - 1 } else { 1 };
        self.index = (self.index + step) % count;
        self.select(text);
    }
}

impl KilnApp {
    pub(crate) fn show_editor_workspace(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 0.0;
        self.show_file_tabs(ui);
        if self.studio.open {
            self.dashboard(ui);
            return;
        }
        if self.show_comparison(ui) {
            return;
        }
        if self.active_file.is_none() {
            empty_state(
                ui,
                Icon::File,
                "No file open",
                "Choose a file in the explorer to edit it.",
                None,
            );
            return;
        }
        self.find_bar(ui);
        self.show_merge_bar(ui);
        self.show_code_editor(ui);
    }

    fn show_file_tabs(&mut self, ui: &mut Ui) {
        let colors = palette(self.settings.theme);
        let (strip, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), STRIP_HEIGHT), Sense::hover());
        ui.painter().rect_filled(strip, 0.0, colors.surface);
        ui.painter().hline(
            strip.x_range(),
            strip.bottom() - 0.5,
            Stroke::new(1.0, colors.border),
        );
        let mut strip_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(strip)
                .layout(Layout::right_to_left(Align::Center)),
        );
        let ui = &mut strip_ui;
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.add_space(SPACE_SM);
        if ui
            .selectable_label(
                self.studio.open,
                if self.studio.open {
                    "Back to code"
                } else {
                    "Dashboard"
                },
            )
            .on_hover_text("Devices, builds, serial tools and deployment")
            .clicked()
        {
            self.studio.open = !self.studio.open;
        }
        if self.active_file.is_some() {
            ui.add_space(6.0);
            let dirty = self.editors.lock().is_ok_and(|editors| {
                self.active_file
                    .as_ref()
                    .is_some_and(|p| editors.is_dirty(p))
            });
            if icon_button_enabled(ui, Icon::Save, false, dirty, "Save  (Ctrl+S)").clicked() {
                self.save_active();
            }
            if icon_button(
                ui,
                Icon::Search,
                self.find.visible,
                "Find and replace  (Ctrl+F)",
            )
            .clicked()
            {
                if self.find.visible {
                    self.find.visible = false;
                } else {
                    self.find.open();
                }
            }
            if icon_button(ui, Icon::Redo, false, "Redo  (Ctrl+Y)").clicked() {
                self.editor_history(true);
            }
            if icon_button(ui, Icon::Undo, false, "Undo  (Ctrl+Z)").clicked() {
                self.editor_history(false);
            }
            ui.add_space(SPACE_SM);
        }

        let mut select = None;
        let mut close = None;
        ui.with_layout(Layout::left_to_right(Align::Min), |ui| {
            ScrollArea::horizontal()
                .id_salt("editor-tabs")
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        for path in self.open_paths() {
                            match self.file_tab(ui, &path, &colors) {
                                Some(TabAction::Select) => select = Some(path),
                                Some(TabAction::Close) => close = Some(path),
                                None => {}
                            }
                        }
                    });
                });
        });
        if let Some(path) = select {
            if let Err(error) = self.select_file(path) {
                self.error = Some(error.to_string());
            }
        }
        if let Some(path) = close {
            self.request_close(path);
        }
    }

    fn file_tab(&self, ui: &mut Ui, path: &PathBuf, colors: &Palette) -> Option<TabAction> {
        let active = self.active_file.as_ref() == Some(path);
        let dirty = self
            .editors
            .lock()
            .is_ok_and(|editors| editors.is_dirty(path));
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let font = FontId::proportional(TEXT_BODY);
        let text = measure(ui, &name, font.clone()).size().x.min(220.0) + 1.0;
        let (rect, response) =
            ui.allocate_exact_size(vec2((text + 62.0).round(), STRIP_HEIGHT), Sense::click());
        let y = rect.center().y;
        let painter = ui.painter();
        if active {
            // The open file's tab joins the editor below it.
            painter.rect_filled(rect, 0.0, colors.canvas);
            painter.rect_filled(
                Rect::from_min_size(rect.min, vec2(rect.width(), 2.0)),
                0.0,
                colors.accent,
            );
        } else if response.hovered() {
            painter.rect_filled(
                rect.with_max_y(rect.bottom() - 1.0),
                0.0,
                colors.surface_hover,
            );
        }
        painter.vline(
            rect.right() - 0.5,
            rect.y_range(),
            Stroke::new(1.0, colors.border),
        );
        file_mark(ui, path, pos2(rect.left() + 17.0, y));
        text_at(
            ui.painter(),
            pos2(rect.left() + 29.0, y),
            Align2::LEFT_CENTER,
            &name,
            font,
            if active || response.hovered() {
                colors.text
            } else {
                colors.text_secondary
            },
            220.0,
        );

        let close_rect = Rect::from_center_size(pos2(rect.right() - 17.0, y), Vec2::splat(24.0));
        let close = ui.interact(
            close_rect,
            ui.scope_id().with(("tab-close", path)),
            Sense::click(),
        );
        close.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Close {name}"))
        });
        if close.hovered() {
            ui.painter().rect_filled(
                close_rect,
                CornerRadius::same(RADIUS_XS),
                colors.surface_active,
            );
        }
        crate::components::focus_ring(ui, close_rect, &close);
        if dirty && !close.hovered() {
            ui.painter()
                .circle_filled(close_rect.center(), 3.5, colors.accent);
        } else if active || response.hovered() || close.hovered() || close.has_focus() {
            icons::paint_centered(
                ui.painter(),
                Icon::Close,
                close_rect.center(),
                12.0,
                if close.hovered() {
                    colors.text
                } else {
                    colors.muted
                },
            );
        }

        // Keep the tab of a newly opened file in view.
        let shown = ui.scope_id().with("last-active-tab");
        if active && ui.data(|data| data.get_temp::<PathBuf>(shown)).as_ref() != Some(path) {
            response.scroll_to_me(None);
            ui.data_mut(|data| data.insert_temp(shown, path.clone()));
        }

        crate::components::focus_ring(ui, rect, &response);
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, active, &name));
        let response = response.on_hover_text(slashed(path));
        if close.clicked() || response.middle_clicked() {
            Some(TabAction::Close)
        } else if response.clicked() {
            Some(TabAction::Select)
        } else {
            None
        }
    }

    fn find_bar(&mut self, ui: &mut Ui) {
        if !self.find.visible {
            return;
        }
        let colors = palette(self.settings.theme);
        let matches = self.find.matches(&self.editor_text);
        let count = matches.len();
        let mut replace = None;
        Frame::new()
            .fill(colors.surface)
            .inner_margin(Margin::symmetric(SPACE_SM as i8, 5))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let width = ((ui.available_width() - 400.0) / 2.0).clamp(110.0, 240.0);
                    let find = &mut self.find;
                    let query = field(ui, &mut find.query, "Find", width);
                    if std::mem::take(&mut find.focus) {
                        query.request_focus();
                    }
                    let submitted = crate::components::submitted(ui, &query);
                    let backwards = ui.input(|input| input.modifiers.shift);
                    if ui
                        .selectable_label(find.match_case, "Aa")
                        .on_hover_text("Match case")
                        .clicked()
                    {
                        find.match_case = !find.match_case;
                        find.index = 0;
                        find.select(&self.editor_text);
                    }
                    let position = if find.query.is_empty() {
                        String::new()
                    } else if count == 0 {
                        "No results".into()
                    } else {
                        format!("{} of {count}", find.index.min(count - 1) + 1)
                    };
                    ui.add_sized(
                        [72.0, 20.0],
                        egui::Label::new(
                            RichText::new(position)
                                .size(TEXT_SMALL)
                                .color(colors.text_secondary),
                        ),
                    );
                    let any = count > 0;
                    let previous = icon_button_enabled(
                        ui,
                        Icon::ArrowUp,
                        false,
                        any,
                        "Previous match  (Shift+Enter)",
                    );
                    let next =
                        icon_button_enabled(ui, Icon::ArrowDown, false, any, "Next match  (Enter)");
                    if query.changed() {
                        find.index = 0;
                        find.select(&self.editor_text);
                    } else if previous.clicked() || (submitted && backwards) {
                        find.step(&self.editor_text, count, true);
                    } else if next.clicked() || submitted {
                        find.step(&self.editor_text, count, false);
                    }
                    if submitted {
                        query.request_focus();
                    }
                    ui.add_space(SPACE_SM);
                    field(ui, &mut find.replacement, "Replace with", width);
                    if text_button(ui, "Replace", ButtonKind::Quiet, any).clicked() {
                        let current = find.index.min(count - 1);
                        replace = Some(current..current + 1);
                    }
                    if text_button(ui, "All", ButtonKind::Quiet, any)
                        .on_hover_text("Replace every match")
                        .clicked()
                    {
                        replace = Some(0..count);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, Icon::Close, false, "Close  (Esc)").clicked() {
                            find.visible = false;
                        }
                    });
                });
            });
        crate::components::hairline(ui);
        if ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape)) {
            self.find.visible = false;
        }
        if let Some(which) = replace {
            self.replace_matches(&matches, which);
        }
    }

    fn replace_matches(&mut self, matches: &[(usize, usize)], which: Range<usize>) {
        let total = which.len();
        let mut edited = String::with_capacity(self.editor_text.len());
        let mut rest = self.editor_text.as_str();
        let mut at = 0;
        for &(start, end) in &matches[which] {
            let from = byte_at(rest, start - at);
            edited.push_str(&rest[..from]);
            edited.push_str(&self.find.replacement);
            rest = &rest[from + byte_at(&rest[from..], end - start)..];
            at = end;
        }
        edited.push_str(rest);
        self.editor_text = edited;
        self.commit_editor_text();
        if total == 1 {
            // Move on to the match that followed the one just replaced.
            let remaining = self.find.matches(&self.editor_text).len();
            self.find.index = self.find.index.min(remaining.saturating_sub(1));
            self.find.select(&self.editor_text);
        } else {
            self.find.reset_match();
            self.status = format!("Replaced {total} matches");
        }
    }

    fn show_code_editor(&mut self, ui: &mut Ui) {
        let Some(path) = self.active_file.clone() else {
            return;
        };
        // Ctrl and the wheel change the code size the way other editors do. The
        // event is consumed, and only while the pointer is over the code.
        let over = ui.input(|input| {
            input
                .pointer
                .hover_pos()
                .is_some_and(|at| ui.max_rect().contains(at))
        }) && !self.terminal_focused;
        if over {
            let mut step = 0.0f32;
            ui.input_mut(|input| {
                input.events.retain(|event| match event {
                    egui::Event::MouseWheel {
                        delta, modifiers, ..
                    } if modifiers.command => {
                        step += delta.y.signum();
                        false
                    }
                    _ => true,
                });
            });
            if step != 0.0 {
                self.settings.editor_font_size =
                    (self.settings.editor_font_size + step * 0.5).clamp(10.0, 24.0);
                ui.ctx().request_repaint();
            }
        }
        let theme = self.settings.editor_theme.unwrap_or(self.settings.theme);
        let colors = palette(theme);
        let editor_id = ui.make_persistent_id((
            "kiln-code-editor",
            self.project.as_ref().map(|project| project.root()),
            &path,
        ));
        let focused = ui.memory(|memory| memory.has_focus(editor_id)) && ui.is_enabled();
        // Lines to scroll by without moving the caret.
        let mut scroll = 0.0f32;
        if focused {
            // The document keeps the history, so undo also covers edits made
            // by the assistant and by replace.
            let shift = Modifiers::COMMAND | Modifiers::SHIFT;
            let key = |modifiers, key| ui.input_mut(|input| input.consume_key(modifiers, key));
            if key(shift, Key::Z) || key(Modifiers::COMMAND, Key::Y) {
                self.editor_history(true);
            } else if key(Modifiers::COMMAND, Key::Z) {
                self.editor_history(false);
            }
            if key(Modifiers::COMMAND, Key::ArrowUp) {
                scroll = 1.0;
            } else if key(Modifiers::COMMAND, Key::ArrowDown) {
                scroll = -1.0;
            }
            if key(shift, Key::OpenBracket) {
                if let Some(line) = self.highlight.block_around(self.cursor_line - 1) {
                    self.highlight.toggle(line);
                }
            } else if key(shift, Key::CloseBracket)
                && self.highlight.is_folded(self.cursor_line - 1)
            {
                self.highlight.toggle(self.cursor_line - 1);
            }
        }

        let marks = self.marks(&path);
        let before = self.needs_old_text().then(|| self.editor_text.clone());
        let mut text = std::mem::take(&mut self.editor_text);
        let mut cache = std::mem::take(&mut self.highlight);
        let mut changed = false;
        // A selection to apply before drawing, and whether to centre it.
        let mut target = self
            .pending_caret
            .take()
            .map(|caret| ((caret, caret), false));
        if let Some((start, end)) = self.find.selection.take() {
            target = Some(((start, end), true));
        }
        // A sidebar click is also a click outside the TextEdit. Let that
        // event settle before the editor takes focus for the jump.
        let clicked_elsewhere = ui.input(|input| input.pointer.any_click());
        if self.pending_jump.is_some() && clicked_elsewhere {
            ui.ctx().request_repaint();
        } else if let Some((line, column)) = self.pending_jump.take() {
            if let Some(caret) = char_index(&text, line, column) {
                target = Some(((caret, caret), true));
                ui.memory_mut(|memory| memory.request_focus(editor_id));
            }
        }

        let selection = target.map(|(range, _)| range).unwrap_or_else(|| {
            egui::text_edit::TextEditState::load(ui.ctx(), editor_id)
                .and_then(|state| state.cursor.char_range())
                .map(|range| {
                    let range = range.as_sorted_char_range();
                    (range.start.0, range.end.0)
                })
                .unwrap_or_default()
        });
        if focused && ui.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::D)) {
            if selection.0 == selection.1 {
                let word = crate::cursors::word_around(&text, selection.1);
                target = Some((word, false));
            } else if let Some(next) = crate::cursors::next_match(&text, selection, &self.carets) {
                self.carets.push(selection);
                target = Some((next, false));
            }
        }
        // A click with Alt adds a caret, and one without goes back to one.
        let pressed = ui.input(|input| {
            let at = input.pointer.interact_pos().filter(|_| {
                input.pointer.primary_pressed()
                    && ui
                        .max_rect()
                        .contains(input.pointer.interact_pos().unwrap_or_default())
            });
            at.map(|_| input.modifiers.alt)
        });
        match pressed {
            Some(true) if focused => self.carets.push(selection),
            Some(_) => self.carets.clear(),
            None => {}
        }
        if !focused && !self.carets.is_empty() {
            // Escape takes the focus away before it gets here. It means one
            // caret again, not leaving the editor.
            if ui.input(|input| input.key_pressed(Key::Escape)) {
                ui.memory_mut(|memory| memory.request_focus(editor_id));
            }
            self.carets.clear();
        }
        if focused && !self.carets.is_empty() {
            let edit = crate::cursors::keys(ui, &text, selection, &mut self.carets);
            if let Some((edited, range)) = edit {
                changed = edited != text;
                text = edited;
                target = Some((range, false));
                self.completion.close();
            }
        }
        if let Some(((start, _), _)) = target {
            let line = text[..byte_at(&text, start)].matches('\n').count();
            cache.reveal(line);
        }
        let caret = selection.1;
        let word = completion::word_at(&text, caret);
        let suggestions = if focused
            && self.completion.is_open()
            && selection.0 == caret
            && self.carets.is_empty()
        {
            self.ask_completion(&text, &word);
            let mut found = self.server_suggestions(&word);
            let own = completion::suggestions(&text, &word);
            if found.is_empty() {
                found = own;
            } else {
                // Whole statements are something a server does not offer.
                let mut whole: Vec<_> = own
                    .into_iter()
                    .filter(|item| item.kind == completion::Kind::Snippet)
                    .collect();
                whole.append(&mut found);
                found = whole;
            }
            found
        } else {
            if !self.completion.is_open() {
                self.forget_completion();
            }
            Vec::new()
        };
        let mut accepted = None;
        if !suggestions.is_empty() {
            accepted = self.completion_keys(ui, &suggestions, word.is_complete());
        }
        if let Some(index) = accepted {
            let (edited, position) = completion::accept(&text, &word, caret, &suggestions[index]);
            text = edited;
            target = Some(((position, position), false));
            changed = true;
        } else if focused && self.carets.is_empty() {
            let comment = match crate::syntax::Language::of(&path) {
                crate::syntax::Language::Cpp => Some("//"),
                crate::syntax::Language::Ini => Some(";"),
                crate::syntax::Language::Plain => None,
            };
            let edit = line_keys(ui, &text, selection, comment)
                .or_else(|| typing_keys(ui, &text, selection));
            if let Some((edited, range)) = edit {
                text = edited;
                target = Some((range, false));
                changed = true;
            }
        }
        if let Some(((start, end), _)) = target {
            let mut state =
                egui::text_edit::TextEditState::load(ui.ctx(), editor_id).unwrap_or_default();
            state.cursor.set_char_range(Some(CCursorRange::two(
                CCursor::new(start),
                CCursor::new(end),
            )));
            state.store(ui.ctx(), editor_id);
        }

        let font = FontId::monospace(self.settings.editor_font_size);
        let row_height = ui.fonts_mut(|fonts| fonts.row_height(&font));
        let digit = ui.fonts_mut(|fonts| fonts.glyph_width(&font, '0'));
        let line_count = text.matches('\n').count() + 1;
        let digits = line_count.to_string().len().max(3) as f32;
        let area = ui.available_rect_before_wrap();
        let gutter = area.with_max_x(area.left() + digits * digit + 42.0);
        let body = area.with_min_x(gutter.right());
        ui.painter().rect_filled(area, 0.0, colors.canvas);
        let style = crate::code_view::Style {
            path: &path,
            font: &font,
            theme,
            colors: syntax_colors(theme),
        };
        ui.fonts_mut(|fonts| cache.layout(fonts, &text, &style));
        let size = vec2((cache.width() + 60.0).max(body.width()), body.height());

        let found = if self.find.visible {
            self.find.matches(&text)
        } else {
            Vec::new()
        };
        let mut layouter = |ui: &Ui, buffer: &dyn egui::TextBuffer, _wrap_width: f32| {
            ui.fonts_mut(|fonts| cache.layout(fonts, buffer.as_str(), &style))
        };
        let stopped = self.stopped_line();
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body));
        let output = ScrollArea::both()
            .id_salt(("editor-scroll", &path))
            .auto_shrink([false, false])
            .show(&mut child, |ui| {
                if scroll != 0.0 {
                    ui.scroll_with_delta(vec2(0.0, scroll * row_height));
                }
                ui.visuals_mut().selection.bg_fill = colors.accent_soft;
                ui.visuals_mut().selection.stroke.color = colors.text;
                ui.visuals_mut().text_cursor.stroke.color = colors.text;
                let behind = ui.painter().add(Shape::Noop);
                let output = TextEdit::multiline(&mut text)
                    .id(editor_id)
                    .font(font.clone())
                    .desired_width(size.x)
                    .desired_rows(1)
                    .min_size(size)
                    .margin(Margin {
                        left: 12,
                        right: 24,
                        top: 14,
                        bottom: 48,
                    })
                    .frame(Frame::NONE)
                    .lock_focus(true)
                    .layouter(&mut layouter)
                    .show(ui);
                crate::components::name(ui, &output.response, "Code editor");
                let place = |position: usize| {
                    output
                        .galley
                        .pos_from_cursor(CCursor::new(position))
                        .translate(output.galley_pos.to_vec2())
                };
                let mut shapes = Vec::new();
                let shown = Shown::of(&output.galley, output.galley_pos.y, ui.clip_rect());
                if let Some((line, innermost)) = stopped {
                    if let Some(at) = char_index(&text, line, 1) {
                        let row =
                            Rect::from_x_y_ranges(ui.clip_rect().x_range(), place(at).y_range());
                        crate::debugger::paint_stopped(ui.painter(), row, &colors, innermost);
                    }
                }
                let collapsed = output.cursor_range.filter(|range| range.is_empty());
                if let Some(range) = collapsed {
                    let line = place(range.primary.index.0);
                    shapes.push(Shape::rect_filled(
                        Rect::from_x_y_ranges(ui.clip_rect().x_range(), line.y_range()),
                        0.0,
                        colors.accent.gamma_multiply(0.09),
                    ));
                    let pair = crate::lines::brackets(&text, range.primary.index.0);
                    for at in pair.into_iter().flat_map(|(open, close)| [open, close]) {
                        let rect = place(at).union(place(at + 1));
                        if rect.height() < row_height * 1.5 && ui.is_rect_visible(rect) {
                            shapes.push(Shape::rect_stroke(
                                rect,
                                CornerRadius::same(2),
                                Stroke::new(1.0, colors.muted),
                                egui::StrokeKind::Outside,
                            ));
                        }
                    }
                }
                for (start, end) in &self.carets {
                    if !shown.touches(*start, *end) {
                        continue;
                    }
                    for rect in shown.pieces(&output, *start, *end) {
                        shapes.push(Shape::rect_filled(rect, 0.0, colors.accent_soft));
                    }
                    let caret = place(*end).expand2(vec2(1.0, 0.0));
                    shapes.push(Shape::rect_filled(caret, 0.0, colors.text));
                }
                for (index, (start, end)) in found.iter().enumerate() {
                    if !shown.touches(*start, *end) {
                        continue;
                    }
                    let rect = place(*start).union(place(*end));
                    if !ui.is_rect_visible(rect) {
                        continue;
                    }
                    let current = index == self.find.index;
                    shapes.push(Shape::rect_filled(
                        rect,
                        CornerRadius::same(2),
                        colors
                            .warning
                            .gamma_multiply(if current { 0.5 } else { 0.22 }),
                    ));
                }
                let marks: Vec<Mark> = marks
                    .iter()
                    .filter(|mark| shown.lines.contains(&(mark.line - 1).min(line_count - 1)))
                    .cloned()
                    .collect();
                for mark in &marks {
                    let Some(line) = text.lines().nth(mark.line.saturating_sub(1)) else {
                        continue;
                    };
                    let from = match mark.column {
                        Some(column) => column - 1,
                        None => line.len() - line.trim_start().len(),
                    };
                    // The name the remark is about, or the whole statement.
                    let rest = line.chars().skip(from);
                    let word = |c: &char| c.is_alphanumeric() || *c == '_';
                    let length = match mark.column {
                        Some(_) => rest.take_while(word).count().max(1),
                        None => line.trim().chars().count().max(1),
                    };
                    let Some(start) = char_index(&text, mark.line, from + 1) else {
                        continue;
                    };
                    let span = place(start).union(place(start + length));
                    if !ui.is_rect_visible(span) {
                        continue;
                    }
                    let tone = severity_tone(mark.severity, &colors);
                    shapes.push(squiggle(span, tone));
                }
                ui.painter().set(behind, Shape::Vec(shapes));
                line_remarks(ui, &colors, &text, &marks, font.size, place);
                if let Some(((start, end), centre)) = target {
                    ui.scroll_to_rect(
                        place(start).union(place(end)).expand2(vec2(24.0, 4.0)),
                        centre.then_some(Align::Center),
                    );
                }
                output
            })
            .inner;

        self.highlight = cache;
        if suggestions.is_empty() {
            let name = output
                .response
                .hover_pos()
                .filter(|at| body.contains(*at))
                .and_then(|at| {
                    let cursor = output
                        .galley
                        .cursor_from_pos(at - output.galley_pos)
                        .index
                        .0;
                    // Past the end of a line the nearest name is not meant.
                    let drawn = output
                        .galley
                        .pos_from_cursor(CCursor::new(cursor))
                        .translate(output.galley_pos.to_vec2());
                    ((at.x - drawn.center().x).abs() <= digit * 1.5)
                        .then(|| crate::language::name_at(&text, cursor))?
                });
            if name.is_some() {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(100));
            }
            if let Some(about) = self.hover(name, &text) {
                name_tooltip(ui, editor_id.with("hover"), &colors, &about);
            }
        }
        let git = self.gutter_changes(&text);
        // The gutter stays put while code scrolls sideways beneath its edge.
        let painter = ui.painter_at(gutter);
        let pointer = ui.input(|input| input.pointer.hover_pos());
        let margin = ui
            .interact(gutter, editor_id.with("gutter"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let mut toggled = None;
        let mut folding = None;
        let shown = Shown::of(&output.galley, output.galley_pos.y, gutter);
        for index in shown.lines {
            let row = &output.galley.rows[index];
            if row.size.y == 0.0 {
                continue;
            }
            let y = output.galley_pos.y + row.rect().center().y;
            if let Some((_, change)) = git.iter().find(|(line, _)| *line == index + 1) {
                let edge = gutter.right() - 4.0;
                let (top, bottom) = (y - row_height / 2.0, y + row_height / 2.0);
                match change {
                    LineChange::RemovedAbove => painter.add(Shape::convex_polygon(
                        vec![
                            pos2(edge, top - 4.0),
                            pos2(edge + 5.0, top),
                            pos2(edge, top + 4.0),
                        ],
                        colors.error,
                        Stroke::NONE,
                    )),
                    change => painter.rect_filled(
                        Rect::from_x_y_ranges(edge..=edge + 2.5, top..=bottom),
                        0.0,
                        if *change == LineChange::Added {
                            colors.success
                        } else {
                            colors.warning
                        },
                    ),
                };
            }
            let row = Rect::from_x_y_ranges(
                gutter.x_range(),
                y - row_height / 2.0..=y + row_height / 2.0,
            );
            let dot = pos2(gutter.left() + 9.0, y);
            let hot = margin.hovered() && pointer.is_some_and(|pointer| row.contains(pointer));
            let arrow = pos2(gutter.right() - 14.0, y);
            let folded = self.highlight.is_folded(index);
            let foldable = folded || self.highlight.can_fold(index);
            let on_arrow = hot && pointer.is_some_and(|pointer| pointer.x > arrow.x - 9.0);
            if foldable && (folded || margin.hovered()) {
                let icon = if folded {
                    Icon::ChevronRight
                } else {
                    Icon::ChevronDown
                };
                let tone = if on_arrow { colors.text } else { colors.muted };
                let rect = Rect::from_center_size(arrow, vec2(11.0, 11.0));
                icons::paint(&painter, icon, rect, tone);
            }
            if hot && margin.clicked() {
                if on_arrow && foldable {
                    folding = Some(index);
                } else {
                    toggled = Some(index + 1);
                }
            }
            if folded {
                let end = output.galley.rows[index].rect().right() + output.galley_pos.x;
                let chip = Rect::from_min_size(pos2(end + 6.0, y - 7.0), vec2(24.0, 14.0));
                let response = ui
                    .interact(
                        chip.intersect(body),
                        editor_id.with(("fold", index)),
                        Sense::click(),
                    )
                    .on_hover_text("Show the hidden lines");
                let painter = ui.painter_at(body);
                painter.rect_filled(chip, 3.0, colors.surface_active);
                let centre = Align2::CENTER_CENTER;
                let size = FontId::proportional(TEXT_META);
                painter.text(chip.center(), centre, "…", size, colors.text_secondary);
                if response.clicked() {
                    folding = Some(index);
                }
            }
            let stop = self.debug.stop_at(&path, index + 1);
            if let Some(refused) = stop {
                crate::debugger::paint_stop(&painter, dot, &colors, refused.is_none());
            }
            if let Some(mark) = marks.iter().find(|mark| mark.line == index + 1) {
                let tone = severity_tone(mark.severity, &colors);
                if stop.is_none() {
                    painter.circle_filled(dot, 3.5, tone);
                }
                if pointer.is_some_and(|pointer| row.contains(pointer)) {
                    let of_line: Vec<_> = marks.iter().filter(|m| m.line == mark.line).collect();
                    mark_tooltip(ui, editor_id.with("mark"), &colors, &of_line);
                }
            }
            painter.text(
                pos2(gutter.right() - 26.0, y),
                Align2::RIGHT_CENTER,
                index + 1,
                FontId::monospace((font.size - 1.0).max(9.0)),
                if index + 1 == self.cursor_line {
                    colors.text
                } else {
                    colors.muted.gamma_multiply(0.85)
                },
            );
        }
        if let Some(line) = folding {
            self.highlight.toggle(line);
            ui.ctx().request_repaint();
        }
        if let Some(line) = toggled {
            self.toggle_breakpoint(line);
        }
        ui.advance_cursor_after_rect(area);

        changed |= output.response.changed();
        if !suggestions.is_empty() && accepted.is_none() && !output.response.changed() {
            let anchor = output
                .galley
                .pos_from_cursor(CCursor::new(word.start))
                .translate(output.galley_pos.to_vec2());
            let clicked = suggestion_list(
                ui,
                &colors,
                anchor,
                &suggestions,
                self.completion.index(),
                font.size,
            );
            if let Some(index) = clicked {
                let (edited, position) =
                    completion::accept(&text, &word, caret, &suggestions[index]);
                text = edited;
                changed = true;
                self.pending_caret = Some(position);
                self.completion.close();
                output.response.request_focus();
            }
        }
        if let Some(range) = output.cursor_range {
            let marked = range.as_sorted_char_range();
            let marked = &text[byte_at(&text, marked.start.0)..byte_at(&text, marked.end.0)];
            if marked != self.find.marked {
                let usable = marked.len() <= 200 && !marked.contains('\n');
                self.find.marked = if usable { marked.into() } else { String::new() };
            }
            let caret = byte_at(&text, range.primary.index.0);
            let before = &text[..caret];
            let was = self.cursor_line;
            self.cursor_line = before.matches('\n').count() + 1;
            self.cursor_column = before
                .rsplit('\n')
                .next()
                .unwrap_or_default()
                .chars()
                .count()
                + 1;
            // The caret steps over folded lines. Any other way into them opens
            // the fold.
            if let Some((first, last)) = self.highlight.hidden_in(self.cursor_line - 1) {
                let steps = ui.input(|input| {
                    input.key_pressed(Key::ArrowDown) || input.key_pressed(Key::ArrowUp)
                });
                let line = if self.cursor_line > was { last } else { first };
                match char_index(&text, line + 1, self.cursor_column) {
                    Some(caret) if steps && !changed && range.is_empty() => {
                        self.pending_caret = Some(caret);
                    }
                    _ => {
                        self.highlight.reveal(self.cursor_line - 1);
                    }
                }
                ui.ctx().request_repaint();
            }
            let word = completion::word_at(&text, range.primary.index.0);
            let server = self.language.ready();
            self.completion.observe(&word, changed, server);
        }
        self.editor_text = text;
        if changed {
            if let Some(before) = before {
                self.follow_edit(&before);
            }
            self.commit_editor_text();
        }
        // Ctrl+click follows a name; the click has already moved the caret.
        if output.response.clicked() && ui.input(|input| input.modifiers.command) {
            self.go_to_definition();
        }
    }

    /// Put text at the caret of the open file, as one step to undo.
    pub(crate) fn insert_text(&mut self, addition: &str) {
        if self.active_file.is_none() || self.agent_writing {
            self.error = Some("Open a file to insert the code into.".into());
            return;
        }
        let caret = char_index(&self.editor_text, self.cursor_line, self.cursor_column);
        let caret = caret.unwrap_or_default();
        let at = byte_at(&self.editor_text, caret);
        let before = self.editor_text.clone();
        let addition = addition.replace("\r\n", "\n");
        self.editor_text.insert_str(at, &addition);
        self.pending_caret = Some(caret + addition.chars().count());
        self.follow_edit(&before);
        self.commit_editor_text();
        self.status = "Inserted at the caret. Undo takes it back".into();
    }

    /// Keys the open completion list takes before the editor sees them.
    /// Returns the accepted row.
    fn completion_keys(
        &mut self,
        ui: &Ui,
        suggestions: &[Candidate],
        word_is_complete: bool,
    ) -> Option<usize> {
        let key = |key| ui.input_mut(|input| input.consume_key(Modifiers::NONE, key));
        let count = suggestions.len();
        let index = self.completion.index().min(count - 1);
        if key(Key::ArrowDown) {
            self.completion.select((index + 1) % count);
        } else if key(Key::ArrowUp) {
            self.completion.select((index + count - 1) % count);
        } else if key(Key::Escape) {
            self.completion.close();
        } else if key(Key::Tab)
            // Enter after a finished word such as `INPUT` means a new line,
            // unless a row was chosen on purpose.
            || ((!word_is_complete || self.completion.navigated()) && key(Key::Enter))
        {
            self.completion.close();
            return Some(index);
        }
        None
    }
}

/// The part of the text that is on screen.
struct Shown {
    lines: Range<usize>,
    /// In characters.
    text: Range<usize>,
}

impl Shown {
    fn of(galley: &egui::Galley, top: f32, clip: Rect) -> Self {
        let rows = &galley.rows;
        let first = rows.partition_point(|row| top + row.rect().bottom() < clip.top());
        let last = rows.partition_point(|row| top + row.rect().top() <= clip.bottom());
        let count = |rows: &[egui::epaint::text::PlacedRow]| -> usize {
            rows.iter()
                .map(|row| row.char_count_including_newline().0)
                .sum()
        };
        let start = count(&rows[..first]);
        let last = last.max(first);
        Self {
            lines: first..last,
            text: start..start + count(&rows[first..last]),
        }
    }

    fn touches(&self, start: usize, end: usize) -> bool {
        start <= self.text.end && end >= self.text.start
    }

    /// The boxes, one for each line on screen, that a selection covers.
    fn pieces(
        &self,
        output: &egui::text_edit::TextEditOutput,
        start: usize,
        end: usize,
    ) -> Vec<Rect> {
        let mut found = Vec::new();
        let mut at = self.text.start;
        for row in &output.galley.rows[self.lines.clone()] {
            let length = row.char_count_excluding_newline().0;
            let (from, to) = (start.max(at), end.min(at + length));
            if from < to {
                let x = |at: usize| row.pos.x + row.row.x_offset(egui::text::CharIndex(at));
                let area = row.rect();
                let span = Rect::from_x_y_ranges(x(from - at)..=x(to - at), area.y_range());
                found.push(span.translate(output.galley_pos.to_vec2()));
            }
            at += row.char_count_including_newline().0;
        }
        found
    }
}

enum TabAction {
    Select,
    Close,
}

/// Keys that work on whole lines.
fn line_keys(
    ui: &Ui,
    text: &str,
    (start, end): (usize, usize),
    comment: Option<&str>,
) -> Option<crate::lines::Edit> {
    use crate::lines;
    let key = |modifiers, key| ui.input_mut(|input| input.consume_key(modifiers, key));
    if key(Modifiers::SHIFT | Modifiers::ALT, Key::ArrowDown) {
        return Some(lines::duplicate_lines(text, start, end));
    }
    if key(Modifiers::COMMAND | Modifiers::SHIFT, Key::K) {
        return Some(lines::delete_lines(text, start, end));
    }
    for (direction, up) in [(Key::ArrowUp, true), (Key::ArrowDown, false)] {
        if key(Modifiers::ALT, direction) {
            // At the edge of the file there is nothing to swap with.
            return lines::move_lines(text, start, end, up);
        }
    }
    match comment {
        Some(mark) if key(Modifiers::COMMAND, Key::Slash) => {
            Some(lines::toggle_comment(text, start, end, mark))
        }
        _ => None,
    }
}

/// Keys with code-aware behaviour: Enter keeps the indentation, Tab indents
/// with spaces, and a closing brace lines up with its block.
fn typing_keys(
    ui: &Ui,
    text: &str,
    (start, end): (usize, usize),
) -> Option<(String, (usize, usize))> {
    let key = |modifiers, key| ui.input_mut(|input| input.consume_key(modifiers, key));
    let at = |(text, caret): (String, usize)| (text, (caret, caret));
    if key(Modifiers::SHIFT, Key::Tab) {
        return Some(shift_lines(text, start, end, true));
    }
    if key(Modifiers::NONE, Key::Tab) {
        let selected = &text[byte_at(text, start)..byte_at(text, end)];
        if selected.contains('\n') {
            return Some(shift_lines(text, start, end, false));
        }
        return Some((
            replace_range(text, start..end, INDENT),
            (start + INDENT.len(), start + INDENT.len()),
        ));
    }
    if key(Modifiers::NONE, Key::Enter) {
        return Some(at(new_line(text, start, end)));
    }
    if start == end {
        let brace = |event: &egui::Event| matches!(event, egui::Event::Text(text) if text == "}");
        if ui.input(|input| input.events.iter().any(brace)) {
            let caret = byte_at(text, start);
            let line = &text[text[..caret].rfind('\n').map_or(0, |at| at + 1)..caret];
            if line.ends_with(INDENT) && line.trim().is_empty() {
                ui.input_mut(|input| input.events.retain(|event| !brace(event)));
                let from = start - INDENT.len();
                return Some((replace_range(text, from..start, "}"), (from + 1, from + 1)));
            }
        }
    }
    None
}

/// Insert a line break, carrying the indentation over and opening a block after
/// a brace.
fn new_line(text: &str, start: usize, end: usize) -> (String, usize) {
    let (from, to) = (byte_at(text, start), byte_at(text, end));
    let line = &text[text[..from].rfind('\n').map_or(0, |at| at + 1)..from];
    let indent: String = line
        .chars()
        .take_while(|character| matches!(character, ' ' | '\t'))
        .collect();
    let opens = line.trim_end().ends_with('{');
    let mut inserted = format!("\n{indent}");
    if opens {
        inserted.push_str(INDENT);
    }
    let caret = start + inserted.chars().count();
    if opens && text[to..].starts_with('}') {
        inserted.push('\n');
        inserted.push_str(&indent);
    }
    (replace_range(text, start..end, &inserted), caret)
}

/// Indent or outdent every line the selection touches.
fn shift_lines(text: &str, start: usize, end: usize, outdent: bool) -> (String, (usize, usize)) {
    let (from, to) = (byte_at(text, start), byte_at(text, end));
    let first = text[..from].rfind('\n').map_or(0, |at| at + 1);
    // A selection ending at the start of a line does not include that line.
    let last = if to > from && text[..to].ends_with('\n') {
        to - 1
    } else {
        text[to..].find('\n').map_or(text.len(), |at| to + at)
    };
    let (mut before, mut total) = (0isize, 0isize);
    let lines: Vec<String> = text[first..last]
        .split('\n')
        .enumerate()
        .map(|(index, line)| {
            let (line, change) = if outdent {
                let removed = if line.starts_with('\t') {
                    1
                } else {
                    line.len() - line.trim_start_matches(' ').len()
                }
                .min(INDENT.len());
                (line[removed..].to_owned(), -(removed as isize))
            } else if line.is_empty() {
                (String::new(), 0)
            } else {
                (format!("{INDENT}{line}"), INDENT.len() as isize)
            };
            if index == 0 {
                before = change;
            }
            total += change;
            line
        })
        .collect();
    let line_start = start - text[first..from].chars().count();
    let moved =
        |position: usize, change: isize| position.saturating_add_signed(change).max(line_start);
    (
        format!("{}{}{}", &text[..first], lines.join("\n"), &text[last..]),
        (moved(start, before), moved(end, total)),
    )
}

/// The byte offset of a character position, clamped to the end of the text.
pub(crate) fn byte_at(text: &str, position: usize) -> usize {
    text.char_indices()
        .nth(position)
        .map_or(text.len(), |(byte, _)| byte)
}

fn replace_range(text: &str, range: Range<usize>, with: &str) -> String {
    let (start, end) = (byte_at(text, range.start), byte_at(text, range.end));
    format!("{}{with}{}", &text[..start], &text[end..])
}

/// Where the caret belongs after `before` became `after`: the end of the part
/// that differs.
pub(crate) fn end_of_change(before: &str, after: &str) -> Option<usize> {
    if before == after {
        return None;
    }
    let shorter = before.chars().count().min(after.chars().count());
    let prefix = before
        .chars()
        .zip(after.chars())
        .take_while(|(left, right)| left == right)
        .count();
    let suffix = before
        .chars()
        .rev()
        .zip(after.chars().rev())
        .take_while(|(left, right)| left == right)
        .count()
        .min(shorter - prefix);
    Some(after.chars().count() - suffix)
}

/// The wavy underline people know from other editors.
fn squiggle(span: Rect, tone: Color32) -> Shape {
    let y = span.bottom() - 1.0;
    let steps = (span.width() / 2.5).ceil().max(2.0) as usize;
    let points = (0..=steps)
        .map(|step| {
            let x = (span.left() + step as f32 * 2.5).min(span.right());
            pos2(x, if step % 2 == 0 { y } else { y - 2.0 })
        })
        .collect();
    Shape::line(points, Stroke::new(1.2, tone))
}

/// The worst remark on each line, in words after the code.
fn line_remarks(
    ui: &Ui,
    colors: &Palette,
    text: &str,
    marks: &[Mark],
    size: f32,
    place: impl Fn(usize) -> Rect,
) {
    for group in marks.chunk_by(|a, b| a.line == b.line) {
        let mark = &group[0];
        let Some(end) = char_index(text, mark.line, usize::MAX) else {
            continue;
        };
        let end = place(end);
        let left = end.right() + 28.0;
        let room = ui.clip_rect().right() - left - 12.0;
        if room < 80.0 || !ui.is_rect_visible(end) {
            continue;
        }
        text_at(
            ui.painter(),
            pos2(left, end.center().y),
            Align2::LEFT_CENTER,
            &mark.message,
            FontId::proportional((size - 1.0).max(TEXT_META)),
            severity_tone(mark.severity, colors).gamma_multiply(0.9),
            room,
        );
    }
}

fn mark_tooltip(ui: &Ui, id: egui::Id, colors: &Palette, marks: &[&Mark]) {
    egui::Tooltip::always_open(
        ui.ctx().clone(),
        ui.layer_id(),
        id,
        egui::PopupAnchor::Pointer,
    )
    .show(|ui| {
        ui.set_max_width(420.0);
        for mark in marks {
            ui.label(RichText::new(&mark.message).color(colors.text));
            if !mark.detail.is_empty() {
                ui.label(RichText::new(&mark.detail).color(colors.text_secondary));
            }
        }
    });
}

/// What is known about the name under the pointer.
fn name_tooltip(ui: &Ui, id: egui::Id, colors: &Palette, about: &str) {
    const LINES: usize = 14;
    egui::Tooltip::always_open(
        ui.ctx().clone(),
        ui.layer_id(),
        id,
        egui::PopupAnchor::Pointer,
    )
    .show(|ui| {
        ui.set_max_width(520.0);
        let mut shown: Vec<&str> = about.lines().take(LINES).collect();
        if about.lines().count() > LINES {
            shown.push("…");
        }
        ui.label(
            RichText::new(shown.join("\n"))
                .font(FontId::monospace(TEXT_SMALL))
                .color(colors.text),
        );
    });
}

pub(crate) fn char_index(text: &str, line: usize, column: usize) -> Option<usize> {
    let mut chars = 0;
    for (index, value) in text.split_inclusive('\n').enumerate() {
        if index + 1 == line {
            let line_length = value.trim_end_matches('\n').chars().count();
            return Some(chars + column.saturating_sub(1).min(line_length));
        }
        chars += value.chars().count();
    }
    // A position past the end goes to the last line rather than nowhere.
    Some(chars)
}

/// The completion list, floating under the word being typed. Returns a clicked
/// row.
fn suggestion_list(
    ui: &Ui,
    colors: &Palette,
    anchor: Rect,
    items: &[Candidate],
    selected: usize,
    font_size: f32,
) -> Option<usize> {
    const VISIBLE: usize = 8;
    let selected = selected.min(items.len() - 1);
    let first = (selected + 1).saturating_sub(VISIBLE);
    let shown = &items[first..items.len().min(first + VISIBLE)];
    let font = FontId::monospace((font_size - 1.0).clamp(10.0, 16.0));
    let widest = shown
        .iter()
        .map(|item| measure(ui, &item.text, font.clone()).size().x)
        .fold(0.0, f32::max);
    let width = (widest + 76.0).clamp(260.0, 460.0);
    let row = (font.size + 9.0).round();
    let height = row * shown.len() as f32 + 34.0;
    let screen = ui.ctx().content_rect().shrink(8.0);
    let below = anchor.bottom() + 3.0;
    let origin = pos2(
        (anchor.left() - 10.0).min(screen.right() - width),
        if below + height > screen.bottom() {
            anchor.top() - height - 3.0
        } else {
            below
        },
    );
    let mut clicked = None;
    egui::Area::new(egui::Id::unique("completion-list"))
        .order(egui::Order::Foreground)
        .fixed_pos(origin)
        .show(ui.ctx(), |ui| {
            let frame = Rect::from_min_size(origin, vec2(width, height));
            let painter = ui.painter();
            painter.add(
                egui::epaint::Shadow {
                    offset: [0, 6],
                    blur: 18,
                    spread: 0,
                    color: colors.shadow,
                }
                .as_shape(frame, CornerRadius::same(RADIUS_MD)),
            );
            painter.rect(
                frame,
                CornerRadius::same(RADIUS_MD),
                colors.overlay,
                Stroke::new(1.0, colors.border_strong),
                egui::StrokeKind::Inside,
            );
            for (offset, item) in shown.iter().enumerate() {
                let index = first + offset;
                let rect = Rect::from_min_size(
                    frame.min + vec2(4.0, 4.0 + offset as f32 * row),
                    vec2(width - 8.0, row),
                );
                let response = ui.interact(
                    rect,
                    ui.scope_id().with(("suggestion", index)),
                    Sense::click(),
                );
                let fill = if index == selected {
                    colors.surface_active
                } else if response.hovered() {
                    colors.surface_hover
                } else {
                    Color32::TRANSPARENT
                };
                let y = rect.center().y;
                ui.painter()
                    .rect_filled(rect, CornerRadius::same(RADIUS_XS), fill);
                text_at(
                    ui.painter(),
                    pos2(rect.left() + 8.0, y),
                    Align2::LEFT_CENTER,
                    &item.text,
                    font.clone(),
                    colors.text,
                    width - 76.0,
                );
                text_at(
                    ui.painter(),
                    pos2(rect.right() - 8.0, y),
                    Align2::RIGHT_CENTER,
                    item.kind.label(),
                    FontId::proportional(TEXT_META),
                    colors.muted,
                    60.0,
                );
                if response.clicked() {
                    clicked = Some(index);
                }
            }
            let footer = frame.bottom() - 13.0;
            ui.painter().hline(
                frame.x_range().shrink(1.0),
                footer - 12.5,
                Stroke::new(1.0, colors.border),
            );
            text_at(
                ui.painter(),
                pos2(frame.left() + 12.0, footer),
                Align2::LEFT_CENTER,
                &items[selected].detail,
                FontId::proportional(TEXT_META),
                colors.text_secondary,
                width - 24.0,
            );
        });
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_uses_character_offsets_for_non_ascii_text() {
        let mut find = Find {
            query: "é".into(),
            index: 1,
            ..Default::default()
        };
        find.select("🦀é é");
        assert_eq!(find.selection, Some((3, 4)));
    }

    #[test]
    fn find_ignores_case_until_told_otherwise() {
        let mut find = Find {
            query: "led".into(),
            ..Default::default()
        };
        assert_eq!(find.matches("LED led").len(), 2);
        find.match_case = true;
        assert_eq!(find.matches("LED led"), [(4, 7)]);
    }

    #[test]
    fn enter_keeps_indentation_and_opens_blocks() {
        assert_eq!(new_line("  a;", 4, 4), ("  a;\n  ".into(), 7));
        assert_eq!(
            new_line("void f() {}", 10, 10),
            ("void f() {\n  \n}".into(), 13)
        );
        // A selection is replaced by the break.
        assert_eq!(new_line("abc", 1, 2), ("a\nc".into(), 2));
    }

    #[test]
    fn indenting_moves_whole_lines_and_the_selection() {
        let (text, range) = shift_lines("a\nb\nc", 0, 4, false);
        assert_eq!(text, "  a\n  b\nc");
        assert_eq!(range, (2, 8));
        let (text, range) = shift_lines(&text, range.0, range.1, true);
        assert_eq!(text, "a\nb\nc");
        assert_eq!(range, (0, 4));
        // Outdenting from inside the indentation stays on the same line.
        assert_eq!(shift_lines("x\n  y", 3, 3, true), ("x\ny".into(), (2, 2)));
    }

    #[test]
    fn the_caret_follows_undone_text() {
        assert_eq!(end_of_change("ab", "ab"), None);
        assert_eq!(end_of_change("one two", "one"), Some(3));
        assert_eq!(end_of_change("aa", "aaa"), Some(3));
        assert_eq!(end_of_change("x🦀z", "xyyz"), Some(3));
    }

    #[test]
    fn jumps_past_the_end_land_on_the_last_line() {
        assert_eq!(char_index("ab\ncd", 2, 9), Some(5));
        assert_eq!(char_index("ab\ncd", 40, 1), Some(5));
    }
}
