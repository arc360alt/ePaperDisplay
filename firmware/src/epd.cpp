#include "epd.h"
#include <SPI.h>

namespace {
constexpr int PIN_SCK = 12, PIN_MOSI = 11, PIN_CS = 45, PIN_DC = 46, PIN_RST = 47, PIN_BUSY = 48, PIN_PWR = 7;
constexpr int MEM_STRIDE = 100, HALF = 50;
constexpr size_t HALF_BYTES = HALF * EPD_H;

SPIClass bus(FSPI);
SPISettings spiCfg(10000000, MSBFIRST, SPI_MODE0);
uint8_t *cur, *prev, *mem;   // each holds both halves: [0, HALF_BYTES) master, rest slave
bool havePrev = false;
bool powered = false;

void cmd(uint8_t c) {
  digitalWrite(PIN_DC, LOW); digitalWrite(PIN_CS, LOW);
  bus.transfer(c);
  digitalWrite(PIN_CS, HIGH); digitalWrite(PIN_DC, HIGH);
}
void data(uint8_t d) { digitalWrite(PIN_CS, LOW); bus.transfer(d); digitalWrite(PIN_CS, HIGH); }
void cmd(uint8_t c, std::initializer_list<uint8_t> ds) { cmd(c); for (auto d : ds) data(d); }

bool waitIdle(uint32_t timeout = 8000) {
  uint32_t t = millis();
  delay(1);
  while (digitalRead(PIN_BUSY)) {
    if (millis() - t > timeout) return false;
    delay(2);
  }
  return true;
}
bool activate(uint8_t mode) { cmd(0x22, {mode}); cmd(0x20); return waitIdle(); }

void writeRam(uint8_t c, const uint8_t *half) {          // half == nullptr writes zeros
  static uint8_t zeros[256] = {0};
  if (c & 0x80) { cmd(0xCE, {0x31}); cmd(0xCF, {0x0F, 0x01}); }
  else          { cmd(0x4E, {0x00}); cmd(0x4F, {0x0F, 0x01}); }
  cmd(c);
  digitalWrite(PIN_CS, LOW);
  for (size_t i = 0; i < HALF_BYTES; i += 256) {
    size_t n = min((size_t)256, HALF_BYTES - i);
    bus.writeBytes(half ? half + i : zeros, n);
  }
  digitalWrite(PIN_CS, HIGH);
}

void windows() {
  cmd(0x11, {0x05}); cmd(0x44, {0x00, 0x31}); cmd(0x45, {0x0F, 0x01, 0x00, 0x00});
  cmd(0x91, {0x04}); cmd(0xC4, {0x31, 0x00}); cmd(0xC5, {0x0F, 0x01, 0x00, 0x00});
}

bool initPanel() {
  digitalWrite(PIN_RST, HIGH); delay(10);
  digitalWrite(PIN_RST, LOW);  delay(10);
  digitalWrite(PIN_RST, HIGH); delay(10);
  if (!waitIdle()) return false;
  cmd(0x12);
  if (!waitIdle()) return false;
  cmd(0x18, {0x80});             // built-in temperature sensor
  if (!activate(0xB1)) return false;
  cmd(0x1A, {0x64, 0x00});       // ask for the fast waveform
  if (!activate(0x91)) return false;
  cmd(0x3C, {0x03});
  windows();
  return true;
}

// Rearrange the logical image into the order the two controllers scan it.
// Columns 396..403 of the 800-column memory are not wired to glass.
void arrange(const uint8_t *img, bool flip) {
  memset(mem, 0xFF, MEM_STRIDE * EPD_H);
  for (int y = 0; y < EPD_H; y++) {
    const uint8_t *src = img + y * EPD_STRIDE;
    for (int x = 0; x < EPD_W; x++) {
      if (src[x >> 3] & (0x80 >> (x & 7))) continue;
      int px = flip ? EPD_W - 1 - x : x, py = flip ? EPD_H - 1 - y : y;
      if (px >= 396) px += 8;
      px = 799 - px; py = EPD_H - 1 - py;
      mem[py * MEM_STRIDE + (px >> 3)] &= ~(0x80 >> (px & 7));
    }
  }
  uint8_t *out = cur;
  for (int col = 0; col < MEM_STRIDE; col++)
    for (int row = 0; row < EPD_H; row++) *out++ = mem[row * MEM_STRIDE + col];
}
}  // namespace

bool epd::begin() {
  pinMode(PIN_PWR, OUTPUT); digitalWrite(PIN_PWR, HIGH); powered = true;
  pinMode(PIN_CS, OUTPUT); digitalWrite(PIN_CS, HIGH);
  pinMode(PIN_DC, OUTPUT); pinMode(PIN_RST, OUTPUT); pinMode(PIN_BUSY, INPUT);
  size_t n = MEM_STRIDE * EPD_H;
  cur = (uint8_t *)ps_malloc(n); prev = (uint8_t *)ps_malloc(n); mem = (uint8_t *)ps_malloc(n);
  if (!cur || !prev || !mem) return false;
  bus.begin(PIN_SCK, -1, PIN_MOSI, -1);
  bus.beginTransaction(spiCfg);
  delay(20);
  return initPanel();
}

bool epd::show(const uint8_t *image, bool full, bool flip) {
  if (!cur || !prev || !mem) return false;
  if (!powered) {
    digitalWrite(PIN_CS, HIGH); digitalWrite(PIN_PWR, HIGH); delay(20);
    powered = true; havePrev = false;        // initPanel below resets it out of deep sleep
  }
  arrange(image, flip);
  full = full || !havePrev;
  if (full && !initPanel()) return false;
  windows();
  writeRam(0x24, cur);
  writeRam(0xA4, cur + HALF_BYTES);
  // For a full refresh the "old" plane must be zero; for a partial one it is what is on the glass.
  writeRam(0x26, full ? nullptr : prev);
  writeRam(0xA6, full ? nullptr : prev + HALF_BYTES);
  if (!activate(full ? 0xF7 : 0xDC)) { havePrev = false; initPanel(); return false; }
  if (!full) activate(0x83);     // drop the high-voltage rails while idle
  std::swap(cur, prev);
  havePrev = true;
  return true;
}

void epd::sleep() {
  if (!powered) return;
  cmd(0x10, {0x01});             // deep sleep: only a hardware reset brings it back
  delay(10);
  // Keep the control lines low so they do not feed the unpowered panel.
  digitalWrite(PIN_CS, LOW); digitalWrite(PIN_DC, LOW); digitalWrite(PIN_RST, LOW);
  digitalWrite(PIN_PWR, LOW);
  powered = false; havePrev = false;
}
