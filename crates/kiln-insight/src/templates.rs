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
    (
        "RobotRange",
        "Robotics · sample an analog distance sensor on A0 without driving motors",
        r#"void setup() {
  Serial.begin(115200);
}
void loop() {
  int raw = analogRead(A0);
  Serial.print("range_raw:");
  Serial.println(raw);
  delay(100);
}
"#,
    ),
    (
        "DisplayCounter",
        "Display · HD44780 16x2 LCD with LiquidCrystal",
        r#"#include <LiquidCrystal.h>
LiquidCrystal lcd(12, 11, 5, 4, 3, 2);
void setup() {
  lcd.begin(16, 2);
  lcd.print("Kiln uptime");
}
void loop() {
  lcd.setCursor(0, 1);
  lcd.print(millis() / 1000);
  lcd.print(" seconds");
  delay(250);
}
"#,
    ),
    (
        "ESP32Network",
        "IoT · ESP32 Wi-Fi network count without credentials",
        r#"#include <WiFi.h>
void setup() {
  Serial.begin(115200);
  WiFi.mode(WIFI_STA);
}
void loop() {
  int count = WiFi.scanNetworks();
  if (count < 0) Serial.println("scan failed");
  else Serial.printf("networks:%d\n", count);
  WiFi.scanDelete();
  delay(10000);
}
"#,
    ),
    (
        "MicroPython",
        "MicroPython · send a heartbeat over the REPL",
        r#"import time

while True:
    print("alive:1")
    time.sleep(1)
"#,
    ),
];

#[derive(serde::Serialize)]
pub struct Component {
    pub name: &'static str,
    pub template: &'static str,
    pub library: &'static str,
    pub signals: &'static str,
}

pub const COMPONENTS: &[Component] = &[
    Component {
        name: "Push button",
        template: "Button",
        library: "Arduino core",
        signals: "D2 input pull-up, switch to GND",
    },
    Component {
        name: "Analog sensor",
        template: "AnalogPlot",
        library: "Arduino core",
        signals: "Sensor output to A0",
    },
    Component {
        name: "Analog range sensor",
        template: "RobotRange",
        library: "Arduino core",
        signals: "A0 raw measurement, calibrate for your sensor",
    },
    Component {
        name: "I2C peripheral",
        template: "I2CScan",
        library: "Wire",
        signals: "SDA and SCL on the selected board",
    },
    Component {
        name: "HD44780 LCD",
        template: "DisplayCounter",
        library: "LiquidCrystal",
        signals: "RS D12, E D11, LCD D4–D7 to D5, D4, D3, D2",
    },
    Component {
        name: "Onboard LED",
        template: "Blink",
        library: "Arduino core",
        signals: "LED_BUILTIN",
    },
    Component {
        name: "ESP32 Wi-Fi",
        template: "ESP32Network",
        library: "WiFi (ESP32 core)",
        signals: "Integrated radio, no external GPIO",
    },
];

pub fn components(query: &str) -> impl Iterator<Item = &'static Component> {
    let q = query.trim().to_lowercase();
    COMPONENTS.iter().filter(move |c| {
        [c.name, c.template, c.library, c.signals]
            .iter()
            .any(|s| s.to_lowercase().contains(&q))
    })
}

#[test]
fn every_component_has_a_working_template_reference() {
    for c in COMPONENTS {
        assert_eq!(EXAMPLES.iter().filter(|e| e.0 == c.template).count(), 1);
    }
    assert_eq!(components("lcd").count(), 1);
    assert_eq!(components("SDA").count(), 1);
}
