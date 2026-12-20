//! The integrated terminal: a pseudo terminal rendered as a character grid.
//!
//! `kiln-terminal` owns the child process and the VT100 screen; this module
//! draws a screen snapshot, sends keystrokes back, and keeps the pseudo
//! terminal sized to the panel.

use egui::{
    pos2, vec2, Color32, Event, EventFilter, FontId, Key, Modifiers, Pos2, Rect, Sense, Ui,
};
use kiln_terminal::{key_sequence, Key as TerminalKey, Terminal};

use crate::{app::KilnApp, components::empty_state, icons::Icon, theme::palette};

const PADDING_X: f32 = 12.0;
const PADDING_Y: f32 = 6.0;

/// A cell as row and column.
type Cell = (u16, u16);

/// Text marked with the mouse, between two cells of the visible screen.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Selection {
    anchor: Cell,
    head: Cell,
}

impl Selection {
    fn sorted(self) -> (Cell, Cell) {
        (self.anchor.min(self.head), self.anchor.max(self.head))
    }
}

/// One run of identically styled cells inside a row.
#[derive(Debug, PartialEq)]
struct Run {
    text: String,
    fg: Color32,
    bg: Color32,
    column: u16,
    columns: u16,
}

/// What the keyboard asked for in one frame.
#[derive(Debug, Default, PartialEq)]
struct Input {
    bytes: Vec<u8>,
    copy: bool,
}

impl KilnApp {
    /// Start a shell if none is running. The working directory follows the open
    /// project so `arduino-cli` and `pio` resolve the same files Kiln builds.
    pub(crate) fn ensure_terminal(&mut self) {
        if self.terminal.is_some() {
            return;
        }
        let directory = self
            .project
            .as_ref()
            .map(|project| project.root().to_path_buf())
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_default();
        let (cols, rows) = self.terminal_grid;
        let shell = self.settings.terminal_shell.clone();
        match Terminal::start(
            Some(shell.as_str()).filter(|value| !value.trim().is_empty()),
            &directory,
            cols,
            rows,
        ) {
            Ok(terminal) => {
                self.terminal_error = None;
                self.terminal = Some(terminal);
                self.terminal_scroll = 0;
                self.terminal_selection = None;
                self.terminal_focus_pending = true;
            }
            Err(error) => self.terminal_error = Some(error.to_string()),
        }
    }

    pub(crate) fn restart_terminal(&mut self) {
        if let Some(terminal) = self.terminal.take() {
            terminal.kill();
        }
        self.terminal_error = None;
        self.ensure_terminal();
    }

    /// Ask the shell to clear its screen, which also redraws the prompt.
    pub(crate) fn clear_terminal(&mut self) {
        if let Some(terminal) = self.terminal.as_ref() {
            if let Err(error) = terminal.write(b"\x0c") {
                self.error = Some(error.to_string());
            }
        }
        self.terminal_focus_pending = true;
    }

    pub(crate) fn show_terminal(&mut self, ui: &mut Ui) {
        let colors = palette(self.settings.theme);
        // A shell that failed to start is not retried on every frame.
        if self.terminal_error.is_none() {
            self.ensure_terminal();
        }
        let Some(terminal) = self.terminal.as_ref() else {
            let message = self.terminal_error.clone().unwrap_or_default();
            if empty_state(
                ui,
                Icon::Terminal,
                "The terminal could not start",
                &message,
                Some("Try again"),
            ) {
                self.restart_terminal();
            }
            return;
        };

        let font = FontId::monospace((self.settings.editor_font_size - 1.0).clamp(9.0, 22.0));
        let char_width = ui.fonts_mut(|fonts| fonts.glyph_width(&font, 'M')).max(1.0);
        let row_height = (font.size * 1.36).round();
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        let columns = (((rect.width() - PADDING_X * 2.0) / char_width) as u16).max(20);
        let rows = (((rect.height() - PADDING_Y * 2.0) / row_height) as u16).max(2);
        self.terminal_grid = (columns, rows);
        if let Err(error) = terminal.resize(columns, rows) {
            tracing::warn!(%error, "could not resize the terminal");
        }
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Terminal, true, "Terminal"));

        // Opening the panel from a shortcut or a tab should leave the caret in
        // the shell, not in whatever had focus before.
        if response.clicked()
            || response.drag_started()
            || std::mem::take(&mut self.terminal_focus_pending)
        {
            response.request_focus();
        }
        let focused = response.has_focus();
        self.terminal_focused = focused;
        if focused {
            // The shell uses these keys itself: completion, history, vi mode.
            ui.memory_mut(|memory| {
                memory.set_focus_lock_filter(
                    response.id,
                    EventFilter {
                        tab: true,
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        escape: true,
                    },
                );
            });
        }

        let origin = rect.min + vec2(PADDING_X, PADDING_Y);
        let cell_at = |position: Pos2| -> Cell {
            let offset = position - origin;
            (
                (offset.y / row_height).clamp(0.0, f32::from(rows - 1)) as u16,
                (offset.x / char_width)
                    .round()
                    .clamp(0.0, f32::from(columns)) as u16,
            )
        };
        if response.drag_started() {
            let anchor = ui.input(|input| input.pointer.press_origin()).map(cell_at);
            self.terminal_selection = anchor.map(|anchor| Selection {
                anchor,
                head: anchor,
            });
        } else if response.clicked() {
            self.terminal_selection = None;
        }
        if response.dragged() {
            if let (Some(selection), Some(position)) = (
                &mut self.terminal_selection,
                response.interact_pointer_pos(),
            ) {
                selection.head = cell_at(position);
            }
        }

        // The wheel reads history above the live screen.
        if response.contains_pointer() {
            let delta = ui.input(|input| input.smooth_scroll_delta().y);
            let pending = ui.scope_id().with("terminal-scroll");
            let total = ui.data(|data| data.get_temp::<f32>(pending)).unwrap_or(0.0) + delta;
            let lines = (total / row_height).trunc();
            ui.data_mut(|data| data.insert_temp(pending, total - lines * row_height));
            if lines != 0.0 {
                self.terminal_scroll = terminal.scroll_by(lines as isize);
                self.terminal_selection = None;
            }
        }

        if focused {
            let (application_cursor, bracketed) =
                terminal.read(|screen| (screen.application_cursor(), screen.bracketed_paste()));
            let selection = self.terminal_selection.filter(|s| s.anchor != s.head);
            let input = ui.input(|input| {
                read_input(
                    &input.events,
                    application_cursor,
                    bracketed,
                    selection.is_some(),
                )
            });
            if let (true, Some(selection)) = (input.copy, selection) {
                let ((row, column), (end_row, end_column)) = selection.sorted();
                let text = terminal
                    .read(|screen| screen.contents_between(row, column, end_row, end_column));
                ui.ctx().copy_text(text);
                self.terminal_selection = None;
            }
            if !input.bytes.is_empty() {
                // Typing always returns to the live screen.
                terminal.scroll_to_live();
                self.terminal_scroll = 0;
                self.terminal_selection = None;
                if terminal.running() {
                    if let Err(error) = terminal.write(&input.bytes) {
                        self.error = Some(error.to_string());
                    }
                }
            }
        }

        let background = colors.canvas;
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, background);
        if let Some(selection) = self.terminal_selection {
            let ((first, start), (last, end)) = selection.sorted();
            for row in first..=last {
                let from = if row == first { start } else { 0 };
                let to = if row == last { end } else { columns };
                painter.rect_filled(
                    Rect::from_min_size(
                        origin + vec2(f32::from(from) * char_width, f32::from(row) * row_height),
                        vec2(f32::from(to.saturating_sub(from)) * char_width, row_height),
                    ),
                    0.0,
                    colors.accent.gamma_multiply(0.30),
                );
            }
        }
        let (grid, cursor) = terminal.read(|screen| {
            let cursor = (!screen.hide_cursor() && self.terminal_scroll == 0)
                .then(|| screen.cursor_position());
            let grid: Vec<_> = (0..rows)
                .map(|row| row_runs(screen, row, columns, colors.text, background))
                .collect();
            (grid, cursor)
        });
        for (row, runs) in grid.iter().enumerate() {
            let y = origin.y + row as f32 * row_height;
            for run in runs {
                // Each run starts on its own column, so a fallback glyph of
                // another width cannot push the rest of the line out of place.
                let cell = Rect::from_min_size(
                    pos2(origin.x + f32::from(run.column) * char_width, y),
                    vec2(f32::from(run.columns) * char_width, row_height),
                );
                if run.bg != background {
                    painter.rect_filled(cell, 0.0, run.bg);
                }
                if !run.text.trim().is_empty() {
                    let galley = painter.layout_no_wrap(run.text.clone(), font.clone(), run.fg);
                    let top = cell.center().y - galley.size().y / 2.0;
                    painter.galley(pos2(cell.left(), top), galley, run.fg);
                }
            }
        }
        if let Some((row, column)) = cursor.filter(|_| terminal.running()) {
            let cell = Rect::from_min_size(
                origin
                    + vec2(
                        f32::from(column) * char_width,
                        f32::from(row) * row_height + 1.0,
                    ),
                vec2(char_width, row_height - 2.0),
            );
            if focused {
                painter.rect_filled(cell, 0.0, colors.accent.gamma_multiply(0.55));
            } else {
                painter.rect_stroke(
                    cell,
                    0.0,
                    egui::Stroke::new(1.0, colors.muted),
                    egui::StrokeKind::Inside,
                );
            }
        }

        // Output arrives on a reader thread, so keep the frame clock ticking
        // while a shell is alive.
        if terminal.running() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(50));
        }
    }
}

/// Split a screen row into runs of one style. Blank cells become spaces, so
/// columns keep their places.
fn row_runs(
    screen: &kiln_terminal::Screen,
    row: u16,
    columns: u16,
    text: Color32,
    background: Color32,
) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    for column in 0..columns {
        let Some(cell) = screen.cell(row, column) else {
            continue;
        };
        if cell.is_wide_continuation() {
            continue;
        }
        let mut fg = to_color(cell.fgcolor(), text);
        let mut bg = to_color(cell.bgcolor(), background);
        if cell.inverse() {
            std::mem::swap(&mut fg, &mut bg);
        }
        if cell.dim() {
            fg = fg.gamma_multiply(0.7);
        }
        let width = if cell.is_wide() { 2 } else { 1 };
        let contents = if cell.has_contents() {
            cell.contents()
        } else {
            " "
        };
        match runs.last_mut() {
            Some(run) if run.fg == fg && run.bg == bg => {
                run.text.push_str(contents);
                run.columns += width;
            }
            _ => runs.push(Run {
                text: contents.to_owned(),
                fg,
                bg,
                column,
                columns: width,
            }),
        }
    }
    runs
}

/// Translate one frame of events into what the shell should receive.
fn read_input(
    events: &[Event],
    application_cursor: bool,
    bracketed_paste: bool,
    has_selection: bool,
) -> Input {
    let mut input = Input::default();
    for event in events {
        match event {
            Event::Text(text) => input.bytes.extend_from_slice(text.as_bytes()),
            Event::Paste(text) => {
                // Terminals send a carriage return for every line break.
                let text = text.replace("\r\n", "\r").replace('\n', "\r");
                if bracketed_paste {
                    input.bytes.extend_from_slice(b"\x1b[200~");
                    // Pasted text must not be able to end the paste itself.
                    input
                        .bytes
                        .extend_from_slice(text.replace('\x1b', "").as_bytes());
                    input.bytes.extend_from_slice(b"\x1b[201~");
                } else {
                    input.bytes.extend_from_slice(text.as_bytes());
                }
            }
            // The platform turns Ctrl+C and Ctrl+X into clipboard events. With
            // nothing selected they mean what they mean in any shell.
            Event::Copy if has_selection => input.copy = true,
            Event::Copy => input.bytes.push(0x03),
            Event::Cut => input.bytes.push(0x18),
            Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => {
                if let Some(bytes) = key_bytes(*key, *modifiers, application_cursor) {
                    input.bytes.extend_from_slice(&bytes);
                }
            }
            _ => {}
        }
    }
    input
}

/// Translate one key press into the bytes a shell expects.
fn key_bytes(key: Key, modifiers: Modifiers, application_cursor: bool) -> Option<Vec<u8>> {
    // Ctrl+Alt is AltGr on many layouts and arrives as text instead.
    if modifiers.ctrl && !modifiers.alt && !modifiers.shift {
        if let Some(character) = letter(key) {
            return kiln_terminal::keys::control_byte(character).map(|byte| vec![byte]);
        }
    }
    let mapped = match key {
        Key::Tab if modifiers.shift => return Some(b"\x1b[Z".to_vec()),
        Key::Enter => TerminalKey::Enter,
        Key::Tab => TerminalKey::Tab,
        Key::Backspace => TerminalKey::Backspace,
        Key::Escape => TerminalKey::Escape,
        Key::ArrowUp => TerminalKey::Up,
        Key::ArrowDown => TerminalKey::Down,
        Key::ArrowLeft => TerminalKey::Left,
        Key::ArrowRight => TerminalKey::Right,
        Key::Home => TerminalKey::Home,
        Key::End => TerminalKey::End,
        Key::Delete => TerminalKey::Delete,
        Key::Insert => TerminalKey::Insert,
        Key::PageUp => TerminalKey::PageUp,
        Key::PageDown => TerminalKey::PageDown,
        _ => return None,
    };
    Some(key_sequence(mapped, application_cursor).to_vec())
}

/// The letter a key represents, for `Ctrl` combinations.
fn letter(key: Key) -> Option<char> {
    let mut name = key.name().chars();
    let character = name.next()?;
    (name.next().is_none() && character.is_ascii_alphabetic())
        .then(|| character.to_ascii_lowercase())
}

/// Resolve a VT100 colour against the theme's own default, so `ESC[39m` text
/// inherits the palette instead of a hardcoded white.
fn to_color(color: kiln_terminal::Color, default: Color32) -> Color32 {
    let rgb = kiln_terminal::resolve(
        color,
        kiln_terminal::Rgb {
            r: default.r(),
            g: default.g(),
            b: default.b(),
        },
    );
    Color32::from_rgb(rgb.r, rgb.g, rgb.b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(key: Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    #[test]
    fn control_letters_reach_the_shell_as_control_bytes() {
        let control = Modifiers::CTRL | Modifiers::COMMAND;
        let input = read_input(&[press(Key::D, control)], false, false, false);
        assert_eq!(input.bytes, [0x04]);
        assert_eq!(letter(Key::A), Some('a'));
        assert_eq!(letter(Key::Enter), None);
        assert_eq!(letter(Key::F1), None);
    }

    #[test]
    fn copy_interrupts_the_program_unless_text_is_selected() {
        assert_eq!(read_input(&[Event::Copy], false, false, false).bytes, [3]);
        let input = read_input(&[Event::Copy], false, false, true);
        assert!(input.copy && input.bytes.is_empty());
    }

    #[test]
    fn pasted_lines_end_in_carriage_returns() {
        let paste = [Event::Paste("a\r\nb\nc".into())];
        assert_eq!(read_input(&paste, false, false, false).bytes, b"a\rb\rc");
        assert_eq!(
            read_input(&paste, false, true, false).bytes,
            b"\x1b[200~a\rb\rc\x1b[201~"
        );
    }

    #[test]
    fn blank_cells_keep_columns_aligned() {
        let mut parser = kiln_terminal::Parser::new(2, 12, 0);
        // Move past five cells that were never written.
        parser.process(b"ab\x1b[1;8Hcd");
        let runs = row_runs(parser.screen(), 0, 12, Color32::WHITE, Color32::BLACK);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].text, "ab     cd   ");
    }
}
