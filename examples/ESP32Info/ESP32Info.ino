// Select the exact ESP32 board before uploading. No LED or sensor required.
#include <Arduino.h>

#ifndef ARDUINO_ARCH_ESP32
#error "Select an ESP32 board in Boards before verifying this example."
#else
void setup() {
  Serial.begin(115200);
}

void loop() {
  Serial.printf("Chip: %s  Revision: %u  Cores: %u  CPU: %u MHz\n",
                ESP.getChipModel(), (unsigned)ESP.getChipRevision(),
                (unsigned)ESP.getChipCores(), (unsigned)ESP.getCpuFreqMHz());
  Serial.printf("Flash: %u bytes  Free heap: %u bytes  PSRAM: %u bytes\n",
                (unsigned)ESP.getFlashChipSize(), (unsigned)ESP.getFreeHeap(),
                (unsigned)ESP.getPsramSize());
  delay(2000);
}
#endif
