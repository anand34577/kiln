// Source locations in this sketch are used by tests/debugger.rs.
volatile byte history[256];

struct Motor {
  __attribute__((noinline)) void run(int level) {
    digitalWrite(LED_BUILTIN, level > 512);
  }
};

Motor motor;

void setup() {
  Serial.begin(115200);
  pinMode(LED_BUILTIN, OUTPUT);
}

void loop() {
  int level = analogRead(A0);
  history[level % 256]++;
  motor.run(level);
  Serial.println(level);
}
