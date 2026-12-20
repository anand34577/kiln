const uint8_t STATUS_LED = LED_BUILTIN;

void setup() {
  pinMode(STATUS_LED, OUTPUT);
  Serial.begin(115200);
}

void loop() {
  digitalWrite(STATUS_LED, HIGH);
  Serial.println("led:1");
  delay(500);
  digitalWrite(STATUS_LED, LOW);
  Serial.println("led:0");
  delay(500);
}
