#include <Arduino.h>
#include "blink.h"

void setup() {
  pinMode(LED_BUILTIN, OUTPUT);
  Serial.begin(115200);
}

void loop() {
  static unsigned long last = 0;
  static bool on = false;
  const unsigned long now = millis();
  if (blink_due(now, last)) {
    last = now;
    on = !on;
    digitalWrite(LED_BUILTIN, on ? HIGH : LOW);
    Serial.println(on ? "led:1" : "led:0");
  }
}
