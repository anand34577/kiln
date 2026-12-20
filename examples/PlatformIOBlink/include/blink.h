#pragma once

// Unsigned subtraction keeps the interval valid across millis() rollover.
inline bool blink_due(unsigned long now, unsigned long last) {
  return now - last >= 500UL;
}
