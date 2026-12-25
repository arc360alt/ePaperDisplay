#include "link.h"

static SemaphoreHandle_t txLock = xSemaphoreCreateMutex();

uint32_t crc32Update(uint32_t crc, const uint8_t *p, size_t n) {
  crc = ~crc;
  while (n--) {
    crc ^= *p++;
    for (int k = 0; k < 8; k++) crc = (crc >> 1) ^ (0xEDB88320 & -(crc & 1));
  }
  return ~crc;
}

bool Link::begin() {
  if (!buf) buf = (uint8_t *)ps_malloc(MAX_PAYLOAD + 4);
  got = 0;
  return buf != nullptr;
}

void Link::poll(const std::function<void(Link &, uint8_t, uint8_t, const uint8_t *, size_t)> &onMsg) {
  if (!io || !buf) return;
  if (got && millis() - lastByte > 1500) got = 0;   // abandoned half-frame
  int budget = 16384;
  while (budget > 0 && io && io->available() > 0) {
    lastByte = millis();
    if (got < 8) {
      uint8_t b = io->read(); budget--;
      if (got == 0 && b != 0xA5) continue;
      if (got == 1 && b != 0x5A) { got = b == 0xA5 ? 1 : 0; continue; }
      head[got++] = b;
      if (got == 8) {
        uint32_t len; memcpy(&len, head + 4, 4);
        if (len > MAX_PAYLOAD) got = 0;
      }
      continue;
    }
    uint32_t len; memcpy(&len, head + 4, 4);
    size_t want = 8 + len + 4 - got;
    size_t n = min((size_t)io->available(), want);
    n = io->readBytes(buf + got - 8, n);
    if (!n) break;
    got += n; budget -= n;
    if (got == 8 + len + 4) {
      got = 0;
      uint32_t theirs; memcpy(&theirs, buf + len, 4);
      uint32_t ours = crc32Update(crc32Update(0, head + 2, 6), buf, len);
      if (ours == theirs) onMsg(*this, head[2], head[3], buf, len);
      else ack(head[2], head[3], 2);
    }
  }
}

void Link::send(uint8_t type, uint8_t seq, const uint8_t *p, size_t n) {
  if (!io) return;
  uint8_t h[8] = {0xA5, 0x5A, type, seq};
  uint32_t len = n; memcpy(h + 4, &len, 4);
  uint32_t c = crc32Update(crc32Update(0, h + 2, 6), p, n);
  xSemaphoreTake(txLock, portMAX_DELAY);
  io->write(h, 8);
  if (n) io->write(p, n);
  io->write((uint8_t *)&c, 4);
  xSemaphoreGive(txLock);
}
