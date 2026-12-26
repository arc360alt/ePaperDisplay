// Wire protocol shared by USB serial and TCP. Mirrors crates/core/src/protocol.rs.
//   A5 5A | type u8 | seq u8 | len u32le | payload | crc32le(type..payload)
#pragma once
#include <Arduino.h>
#include <functional>

enum Msg : uint8_t {
  HELLO = 0x01, GET_INFO = 0x02, WIFI_SCAN = 0x03, WIFI_SET = 0x04, FRAME = 0x05, SCENES = 0x06,
  SHOW = 0x07, PING = 0x08, SETTINGS = 0x09, IDENTIFY = 0x0A, WIFI_FORGET = 0x0B,
  CONTROLS = 0x0C, KEY = 0x0D, SLEEP = 0x0E,
  ACK = 0x80, INFO = 0x81, CHALLENGE = 0x82, SCAN_RESULT = 0x83, WIFI_RESULT = 0x84, PONG = 0x88, EVENT = 0x90, CONTROL = 0x91,
};
static const size_t MAX_PAYLOAD = 32768;

uint32_t crc32Update(uint32_t crc, const uint8_t *p, size_t n);

struct Link {
  Stream *io = nullptr;
  bool usb = false, authed = false;
  uint8_t nonce[16];
  uint8_t *buf = nullptr;
  uint8_t head[8];
  size_t got = 0;
  uint32_t lastByte = 0;
  bool begin();
  void reset() { got = 0; }
  void poll(const std::function<void(Link &, uint8_t, uint8_t, const uint8_t *, size_t)> &onMsg);
  void send(uint8_t type, uint8_t seq, const uint8_t *p, size_t n);
  void ack(uint8_t type, uint8_t seq, uint8_t status) { uint8_t b[2] = {type, status}; send(ACK, seq, b, 2); }
};
