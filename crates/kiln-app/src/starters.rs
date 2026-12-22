use crate::app::KilnApp;
use egui::Ui;
pub use kiln_insight::templates::EXAMPLES;
use kiln_project::Project;
impl KilnApp {
    pub(crate) fn starter_grid(&mut self, ui: &mut Ui) {
        ui.strong("Start with a working sketch");
        ui.weak("Create an editable copy. Check the selected board and library requirements before uploading.");
        ui.horizontal_wrapped(|ui| {
            for &(name, description, code) in EXAMPLES {
                if ui.button(name).on_hover_text(description).clicked() {
                    if let Err(e) = self.new_starter(name, code) {
                        self.error = Some(e.to_string());
                    }
                }
            }
            if ui.button("Library examples…").clicked() {
                self.open_examples();
            }
        });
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
