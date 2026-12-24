use crate::app::KilnApp;
use crate::{
    components::{text_at, text_button, ButtonKind},
    theme::{semibold, SPACE_MD, SPACE_SM, SPACE_XS, TEXT_BODY, TEXT_SMALL},
};
use egui::{RichText, Ui};
pub use kiln_insight::templates::EXAMPLES;
use kiln_project::Project;
/// One starter: its name, what it does and which parts it needs.
fn starter_card(ui: &mut Ui, name: &str, description: &str, first: bool) -> bool {
    let colors = crate::components::app_palette(ui);
    let spoken = format!("{name}. {description}");
    let (rect, response) = crate::components::list_row(ui, 48.0, false, &spoken);
    let left = rect.left() + SPACE_SM;
    let width = rect.width() - SPACE_SM * 2.0;
    let title = text_at(
        ui.painter(),
        egui::pos2(left, rect.top() + 15.0),
        egui::Align2::LEFT_CENTER,
        name,
        semibold(TEXT_BODY),
        colors.text,
        width,
    );
    if first {
        text_at(
            ui.painter(),
            egui::pos2(title.right() + SPACE_SM, rect.top() + 15.0),
            egui::Align2::LEFT_CENTER,
            "Start here",
            egui::FontId::proportional(TEXT_SMALL),
            colors.accent,
            width - title.width(),
        );
    }
    text_at(
        ui.painter(),
        egui::pos2(left, rect.top() + 34.0),
        egui::Align2::LEFT_CENTER,
        description,
        egui::FontId::proportional(TEXT_SMALL),
        colors.text_secondary,
        width,
    );
    response.on_hover_text(description).clicked()
}
impl KilnApp {
    pub(crate) fn starter_grid(&mut self, ui: &mut Ui) {
        let colors = crate::theme::palette(self.settings.theme);
        ui.label(
            RichText::new("Start with a working sketch")
                .font(semibold(15.0))
                .color(colors.text),
        );
        ui.add_space(SPACE_XS);
        ui.label(
            RichText::new("Create an editable copy. Check the selected board and library requirements before uploading.")
                .size(TEXT_SMALL)
                .color(colors.text_secondary),
        );
        ui.add_space(SPACE_MD);
        let columns = if ui.available_width() < 700.0 { 2 } else { 3 };
        let mut chosen = None;
        for (row, starters) in EXAMPLES.chunks(columns).enumerate() {
            ui.columns(columns, |cells| {
                for (index, (ui, starter)) in cells.iter_mut().zip(starters).enumerate() {
                    if starter_card(ui, starter.0, starter.1, row + index == 0) {
                        chosen = Some((starter.0, starter.2));
                    }
                }
            });
            ui.add_space(SPACE_XS);
        }
        if let Some((name, code)) = chosen {
            if let Err(e) = self.new_starter(name, code) {
                self.error = Some(e.to_string());
            }
        }
        ui.add_space(SPACE_SM);
        if text_button(ui, "Library examples…", ButtonKind::Secondary, true)
            .on_hover_text("Examples that came with the installed libraries")
            .clicked()
        {
            self.open_examples();
        }
    }
    pub(crate) fn new_starter(&mut self, name: &str, code: &str) -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let project = if name == "MicroPython" {
            let root = temp.path().join(name);
            std::fs::create_dir(&root)?;
            std::fs::write(root.join("main.py"), code)?;
            Project::open(root)?
        } else {
            let p = Project::create_arduino(temp.path(), name)?;
            p.write_file(p.main_file()?, code)?;
            p
        };
        let copy = Project::copy_sketch(project.root(), &self.example_folder())?;
        self.open_project(copy)?;
        if self.transition.is_none() {
            if name == "MicroPython" {
                self.studio.open = true;
                self.studio.page = 0;
                self.studio.notice =
                    "Verify checks Python syntax. Review the files in Devices before deployment."
                        .into();
                return Ok(());
            }
            if name.starts_with("ESP32") {
                if !kiln_build::catalog::is_esp32(&self.selected_board) {
                    self.select_target("esp32:esp32:esp32".into());
                }
                self.board_chip = Some("*");
                self.show_activity(crate::app::Activity::Boards);
                self.studio.open = false;
                self.status =
                    "Choose your exact ESP32 board, install support if needed, then Verify.".into();
                return Ok(());
            }
            self.studio.open = true;
            self.studio.notice=format!("{name} is ready. Choose your board and Verify. Use Tests to run a supported AVR sketch without hardware.");
        }
        Ok(())
    }
}
