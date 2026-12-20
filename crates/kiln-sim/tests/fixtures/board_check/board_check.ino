// Built for the Arduino Uno and kept as board_check.elf, so the simulator can
// be tested without a toolchain. Rebuild it with:
//   arduino-cli compile -b arduino:avr:uno --output-dir out .
//   avr-strip --strip-debug -o ../board_check.elf out/board_check.ino.elf
#include <EEPROM.h>
#include <Wire.h>

volatile int presses = 0;
void pressed() { presses++; }

void setup() {
  Serial.begin(115200);
  pinMode(13, OUTPUT);
  pinMode(2, INPUT_PULLUP);
  attachInterrupt(digitalPinToInterrupt(2), pressed, FALLING);
  unsigned long before = millis();
  delay(50);
  Serial.print("waited ");
  Serial.println(millis() - before);
  float ratio = 22.0 / 7.0;
  Serial.print("float ");
  Serial.println(ratio, 4);
  long product = -123456L * 789L;
  Serial.print("long ");
  Serial.println(product);
  Serial.print("divided ");
  Serial.println(product / 1234L);
  EEPROM.write(5, 77);
  Serial.print("eeprom ");
  Serial.println(EEPROM.read(5));
  Wire.begin();
  Wire.beginTransmission(0x3c);
  Serial.print("i2c ");
  Serial.println(Wire.endTransmission());
  digitalWrite(13, HIGH);
  analogWrite(9, 128);
  tone(8, 1000, 20);
}

void loop() {
  if (Serial.available()) {
    String word = Serial.readStringUntil('\n');
    word.toUpperCase();
    Serial.print(word);
    Serial.print(' ');
    Serial.print(analogRead(A1));
    Serial.print(' ');
    Serial.println(presses);
  }
}
