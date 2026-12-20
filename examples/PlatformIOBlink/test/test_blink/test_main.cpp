#include <Arduino.h>
#include <unity.h>
#include <limits.h>
#include "blink.h"

void test_interval() {
  TEST_ASSERT_FALSE(blink_due(509, 10));
  TEST_ASSERT_TRUE(blink_due(510, 10));
}

void test_rollover() {
  TEST_ASSERT_FALSE(blink_due(248, ULONG_MAX - 250));
  TEST_ASSERT_TRUE(blink_due(249, ULONG_MAX - 250));
}

void setup() {
  delay(2000);
  UNITY_BEGIN();
  RUN_TEST(test_interval);
  RUN_TEST(test_rollover);
  UNITY_END();
}

void loop() {}
