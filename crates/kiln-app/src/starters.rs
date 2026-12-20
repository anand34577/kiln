use crate::app::KilnApp;
use egui::Ui;
use kiln_project::Project;
pub const EXAMPLES: &[(&str, &str, &str)] = &[
    (
        "Blink",
        "Onboard LED + serial plot",
        include_str!("../../../examples/Blink/Blink.ino"),
    ),
    (
        "ESP32Info",
        "Report the ESP32 model, memory and CPU speed at 115200 baud",
        include_str!("../../../examples/ESP32Info/ESP32Info.ino"),
    ),
    (
        "Heartbeat",
        "Two tasks without delay()",
        r#"unsigned long lastBlink = 0, lastReport = 0;
bool on = false;

void setup() {
  Serial.begin(115200);
  pinMode(LED_BUILTIN, OUTPUT);
}

void loop() {
  unsigned long now = millis();
  if (now - lastBlink >= 250) {
    lastBlink = now;
    on = !on;
    digitalWrite(LED_BUILTIN, on);
  }
  if (now - lastReport >= 1000) {
    lastReport = now;
    Serial.print("uptime:");
    Serial.println(now / 1000);
  }
}
"#,
    ),
    (
        "AnalogPlot",
        "Read A0 and plot a moving average",
        r#"void setup() {
  Serial.begin(115200);
}

void loop() {
  static float smooth = 0;
  int raw = analogRead(A0);
  smooth += (raw - smooth) / 8;
  Serial.print("raw:");
  Serial.print(raw);
  Serial.print(" filtered:");
  Serial.println(smooth);
  delay(20);
}
"#,
    ),
    (
        "Button",
        "Read a button between pin 2 and ground",
        r#"void setup() {
  pinMode(2, INPUT_PULLUP);
  pinMode(LED_BUILTIN, OUTPUT);
  Serial.begin(115200);
}

void loop() {
  bool pressed = digitalRead(2) == LOW;
  digitalWrite(LED_BUILTIN, pressed);
  Serial.println(pressed ? "button:1" : "button:0");
  delay(30);
}
"#,
    ),
    (
        "SerialControl",
        "Send 1 or 0 to control the onboard LED",
        r#"void setup() {
  pinMode(LED_BUILTIN, OUTPUT);
  Serial.begin(115200);
  Serial.println("Send 1 for on or 0 for off");
}

void loop() {
  int command = Serial.read();
  if (command == '0' || command == '1') {
    digitalWrite(LED_BUILTIN, command == '1');
    Serial.println(command == '1' ? "led:1" : "led:0");
  }
}
"#,
    ),
    (
        "I2CScan",
        "Find I²C peripheral addresses with Wire",
        r#"#include <Wire.h>

void setup() {
  Serial.begin(115200);
  Wire.begin();
}

void loop() {
  Serial.println("Scanning I2C");
  for (byte address = 8; address < 120; ++address) {
    Wire.beginTransmission(address);
    if (Wire.endTransmission() == 0) {
      Serial.print("Found 0x");
      Serial.println(address, HEX);
    }
  }
  delay(3000);
}
"#,
    ),
    (
        "JsonSensor",
        "Send a JSON reading from A0 with ArduinoJson",
        r#"#include <ArduinoJson.h>

void setup() {
  Serial.begin(115200);
}

void loop() {
  JsonDocument sample;
  sample["ms"] = millis();
  sample["raw"] = analogRead(A0);
  serializeJson(sample, Serial);
  Serial.println();
  delay(500);
}
"#,
    ),
];
impl KilnApp {
    pub(crate) fn starter_grid(&mut self, ui: &mut Ui) {
        ui.strong("Start with a working sketch");
        ui.weak("Choose an example to create an editable copy. The default is an Arduino Uno at 115200 baud.");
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
        let project = Project::create_arduino(temp.path(), name)?;
        project.write_file(project.main_file()?, code)?;
        let copy = Project::copy_sketch(project.root(), &self.example_folder())?;
        self.open_project(copy)?;
        if self.transition.is_none() {
            if name == "ESP32Info" {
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
