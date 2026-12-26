// Inkdeck firmware for the Elecrow CrowPanel ESP32-S3 5.79" e-paper display.
// The computer renders scenes and sends finished 1-bit frames; this side stores them in PSRAM,
// flips between them with the dial, and drives the panel.
#include <Arduino.h>
#include <ArduinoJson.h>
#include <ESPmDNS.h>
#include <Preferences.h>
#include <WiFi.h>
#include <esp_random.h>
#include <esp_wifi.h>
#include <mbedtls/md.h>
#include "boot_image.h"
#include "epd.h"
#include "link.h"

static const char *VERSION = "1.2.0";
static const uint16_t TCP_PORT = 7979;
static const int MAX_SCENES = 16;
static const uint32_t OFFLINE_AFTER_MS = 180000;
static const int MAX_CONTROLS = 128;
static const uint32_t REACHABLE_MS = 25000;      // the computer pings every 8 s
static const uint32_t FOCUS_IDLE_MS = 60000;     // leave control mode when nobody is using it

// ---- keys ---------------------------------------------------------------------------------
struct Key { uint8_t pin; const char *name; bool down; uint8_t count; };
static Key keys[] = {{2, "home"}, {1, "exit"}, {6, "prev"}, {4, "next"}, {5, "ok"}};

// ---- shared state (guarded by `lock`) --------------------------------------------------------
static SemaphoreHandle_t lock;
static uint8_t *scenes[MAX_SCENES];
static bool sceneReady[MAX_SCENES];
static int sceneCount = 0, active = 0;
static bool dirty = false, wantFull = false, offline = false, identify = false;
static int fullEvery = 40;
static bool flip = false;
// Hibernating: the panel shows `sleepImg` with its power off, the CPU and radio idle, and the
// display only waits for SLEEP 0 or a key to wake it.
static volatile bool asleep = false;
static bool showSleep = false;
static uint8_t *sleepImg = nullptr;
static volatile bool displayOk = false;
static volatile uint32_t refreshes = 0;
static volatile uint32_t lastContact = 0;
static volatile bool everContacted = false;

// Things on a scene that can be switched, in the order the dial visits them. While `focused`, the
// dial moves between them and Home / Exit act on the selected one instead of on the scene.
struct Control { uint8_t scene, invert; uint32_t id; int16_t x, y, w, h; };
static Control controls[MAX_CONTROLS];
static int controlCount = 0;
static bool focused = false;
static uint32_t selected = 0, lastKey = 0;

// Only touched from loop().
static uint8_t challenge[16];    // from the computer; makes each signed press good for one session
static bool controlsOverUsb = true;
static uint32_t pressCount = 0;

struct KeyEvent { const char *kind, *name; int scene; uint32_t id; bool on; };
static QueueHandle_t events;     // filled by the key task, sent from loop(), which owns the links

struct Guard { Guard() { xSemaphoreTake(lock, portMAX_DELAY); } ~Guard() { xSemaphoreGive(lock); } };

static uint32_t silence() { return max<int32_t>(0, (int32_t)(millis() - lastContact)); }
static bool reachable() { return everContacted && silence() < REACHABLE_MS; }

// These expect `lock` to be held.
static int findControl() {
  for (int i = 0; i < controlCount; i++) if (controls[i].scene == active && controls[i].id == selected) return i;
  return -1;
}
static int stepControl(int from, int dir) {      // next one on this scene, wrapping round
  for (int k = 1; k <= controlCount; k++) {
    int i = ((from + dir * k) % controlCount + controlCount) % controlCount;
    if (controls[i].scene == active) return i;
  }
  return -1;
}
static void wake() { asleep = showSleep = false; dirty = wantFull = true; }
static void setFocus(bool on) {
  if (on && findControl() < 0) {
    int i = stepControl(-1, 1);
    if (i < 0) on = false; else { selected = controls[i].id; dirty = true; }
  }
  if (on != focused) { focused = on; dirty = true; }
}

// ---- connectivity --------------------------------------------------------------------------
static Preferences prefs;
static WiFiServer server(TCP_PORT);
static WiFiClient client, pending;
static Link usb, tcp, tcpPending;
static uint32_t pendingSince = 0;
static String token, deviceName, hostName;
static bool netUp = false;
static bool scanWanted = false;
static volatile bool scanDone = false;
static uint32_t scanStart = 0;
static uint8_t scanSeq = 0;
static bool joining = false;
static uint32_t joinStart = 0;
static uint8_t joinSeq = 0;
static String oldSsid, oldPass;

static void sendJson(Link &l, uint8_t type, uint8_t seq, const JsonDocument &d) {
  String s; serializeJson(d, s);
  l.send(type, seq, (const uint8_t *)s.c_str(), s.length());
}

static void sendInfo(Link &l, uint8_t seq) {
  JsonDocument d;
  d["product"] = "inkdeck"; d["version"] = VERSION; d["proto"] = 3;
  d["id"] = hostName; d["name"] = deviceName;
  d["w"] = EPD_W; d["h"] = EPD_H; d["max_scenes"] = MAX_SCENES;
  d["paired"] = token.length() > 0;
  d["ssid"] = WiFi.SSID(); d["wifi"] = WiFi.status() == WL_CONNECTED;
  d["ip"] = WiFi.status() == WL_CONNECTED ? WiFi.localIP().toString() : "";
  d["port"] = TCP_PORT; d["rssi"] = WiFi.RSSI();
  d["display_ok"] = (bool)displayOk; d["refreshes"] = (uint32_t)refreshes;
  { Guard g; d["scene"] = active; d["scenes"] = sceneCount; }
  d["asleep"] = (bool)asleep;
  d["heap"] = ESP.getFreeHeap(); d["psram"] = ESP.getFreePsram();
  sendJson(l, INFO, seq, d);
}

static void broadcast(const char *k, const char *name, int scene) {
  JsonDocument d;
  d["event"] = k; if (name) d["key"] = name; d["scene"] = scene; d["asleep"] = (bool)asleep;
  if (everContacted) sendJson(usb, EVENT, 0, d);
  if (tcp.io && tcp.authed) sendJson(tcp, EVENT, 0, d);
}

// Signed with the pairing token, so nothing else on the network can pose as the display and switch things.
static void sendControl(uint32_t id, bool on) {
  Link &l = controlsOverUsb ? usb : tcp;
  if (!l.io || !l.authed) return;
  uint8_t m[16 + 9], out[9 + 32];
  uint32_t n = ++pressCount;
  memcpy(out, &id, 4); out[4] = on; memcpy(out + 5, &n, 4);
  memcpy(m, challenge, 16); memcpy(m + 16, out, 9);
  if (mbedtls_md_hmac(mbedtls_md_info_from_type(MBEDTLS_MD_SHA256), (const uint8_t *)token.c_str(),
                      token.length(), m, sizeof m, out + 9)) return;
  l.send(CONTROL, 0, out, sizeof out);
}

static void press(const char *name);

static bool unpack(const uint8_t *p, size_t n, uint8_t *out) {   // PackBits
  size_t i = 0, o = 0;
  while (i < n && o < EPD_BYTES) {
    int8_t c = (int8_t)p[i++];
    if (c >= 0) {
      size_t len = c + 1;
      if (i + len > n || o + len > EPD_BYTES) return false;
      memcpy(out + o, p + i, len); i += len; o += len;
    } else if (c != -128) {
      size_t len = 1 - c;
      if (i >= n || o + len > EPD_BYTES) return false;
      memset(out + o, p[i++], len); o += len;
    }
  }
  return o == EPD_BYTES && i == n;
}

// WiFi.scanNetworks() leaves part of its request uninitialised in this core version, and on this
// board the scan then never finishes. Starting it through the IDF works; the results still land in
// the WiFi object.
static void startScan() {
  wifi_scan_config_t c = {};
  c.scan_type = WIFI_SCAN_TYPE_ACTIVE;
  c.scan_time.active.min = 60; c.scan_time.active.max = 150;
  scanDone = false; scanStart = millis();
  if (esp_wifi_scan_start(&c, false) != ESP_OK) scanDone = true;
}

static void joinWifi(const String &ssid, const String &pass) {
  WiFi.disconnect(); delay(50);
  if (ssid.length()) WiFi.begin(ssid.c_str(), pass.c_str());
}

static void onMessage(Link &l, uint8_t type, uint8_t seq, const uint8_t *p, size_t n) {
  if (!l.usb && !l.authed) {
    // Wi-Fi clients prove they hold the pairing token set over USB; it never crosses the network.
    uint8_t mac[32];
    bool ok = type == HELLO && n == 32 && token.length() &&
      mbedtls_md_hmac(mbedtls_md_info_from_type(MBEDTLS_MD_SHA256), (const uint8_t *)token.c_str(),
                      token.length(), l.nonce, 16, mac) == 0;
    uint8_t diff = ok ? 0 : 1;
    if (ok) for (int i = 0; i < 32; i++) diff |= mac[i] ^ p[i];
    if (diff) { l.ack(type, seq, 3); pendingSince = 1; return; }
    l.authed = true;
    sendInfo(l, seq);
    return;
  }
  lastContact = millis(); everContacted = true;
  switch (type) {
    case HELLO: case GET_INFO: sendInfo(l, seq); break;
    case PING: {
      JsonDocument d;
      { Guard g; d["scene"] = active; d["scenes"] = sceneCount; if (focused) d["focus"] = selected; }
      d["rssi"] = WiFi.RSSI(); d["refreshes"] = (uint32_t)refreshes; d["display_ok"] = (bool)displayOk;
      d["asleep"] = (bool)asleep;
      d["ip"] = WiFi.status() == WL_CONNECTED ? WiFi.localIP().toString() : "";
      sendJson(l, PONG, seq, d);
      break;
    }
    case FRAME: {
      if (n < 3 || p[0] >= MAX_SCENES) { l.ack(type, seq, 1); break; }
      static uint8_t *tmp = (uint8_t *)ps_malloc(EPD_BYTES);
      bool ok = tmp != nullptr;
      if (ok && p[2] == 1) ok = unpack(p + 3, n - 3, tmp);
      else if (ok) { ok = n - 3 == EPD_BYTES; if (ok) memcpy(tmp, p + 3, EPD_BYTES); }
      if (ok) {
        Guard g;
        int s = p[0];
        if (!scenes[s]) scenes[s] = (uint8_t *)ps_malloc(EPD_BYTES);
        if (scenes[s]) {
          bool changed = !sceneReady[s] || memcmp(scenes[s], tmp, EPD_BYTES);
          memcpy(scenes[s], tmp, EPD_BYTES);
          sceneReady[s] = true;
          if (s >= sceneCount) sceneCount = s + 1;
          if (s == active && (changed || (p[1] & 2))) dirty = true;
          if (s == active && (p[1] & 2)) wantFull = true;
        } else ok = false;
      }
      l.ack(type, seq, ok ? 0 : 1);
      break;
    }
    case SCENES: {
      if (n < 1 || p[0] < 1 || p[0] > MAX_SCENES) { l.ack(type, seq, 1); break; }
      { Guard g; sceneCount = p[0]; for (int i = sceneCount; i < MAX_SCENES; i++) sceneReady[i] = false;
        if (active >= sceneCount) { active = 0; focused = false; dirty = true; } }
      l.ack(type, seq, 0);
      break;
    }
    case SHOW: {
      if (n < 2) { l.ack(type, seq, 1); break; }
      { Guard g; if (p[0] < sceneCount) { if (active != p[0]) { focused = false; dirty = true; } active = p[0]; }
        if (p[1] & 2) { wantFull = true; dirty = true; } }
      l.ack(type, seq, 0);
      break;
    }
    case CONTROLS: {             // challenge[16], count, then 14 bytes per control
      if (n < 17 || p[16] > MAX_CONTROLS || n != 17 + 14u * p[16]) { l.ack(type, seq, 1); break; }
      memcpy(challenge, p, 16); controlsOverUsb = l.usb;
      {
        Guard g;
        controlCount = p[16];
        for (int i = 0; i < controlCount; i++) {
          const uint8_t *q = p + 17 + 14 * i; Control &c = controls[i];
          Control was = c;
          c.scene = q[0]; c.invert = q[1]; memcpy(&c.id, q + 2, 4);
          memcpy(&c.x, q + 6, 2); memcpy(&c.y, q + 8, 2); memcpy(&c.w, q + 10, 2); memcpy(&c.h, q + 12, 2);
          if (focused && c.scene == active && c.id == selected && (was.x != c.x || was.y != c.y || was.w != c.w || was.h != c.h)) dirty = true;
        }
        if (focused) setFocus(true);          // the selected one may be gone
      }
      l.ack(type, seq, 0);
      break;
    }
    case KEY:                    // stands in for a finger when testing, cable only
      if (!l.usb) { l.ack(type, seq, 3); break; }
      if (n != 1 || p[0] >= sizeof keys / sizeof *keys) { l.ack(type, seq, 1); break; }
      press(keys[p[0]].name);
      l.ack(type, seq, 0);
      break;
    case SETTINGS: {
      JsonDocument d;
      if (deserializeJson(d, p, n)) { l.ack(type, seq, 1); break; }
      { Guard g; fullEvery = constrain(d["full_every"] | fullEvery, 1, 500);
        bool f = d["flip"] | flip; if (f != flip) { flip = f; dirty = wantFull = true; } }
      if (prefs.getInt("full", -1) != fullEvery) prefs.putInt("full", fullEvery);
      if (prefs.getBool("flip", false) != flip) prefs.putBool("flip", flip);
      l.ack(type, seq, 0);
      break;
    }
    case SLEEP: {                // 1, encoding, image to leave on the glass; or 0 to wake
      if (n < 1) { l.ack(type, seq, 1); break; }
      if (!p[0]) { { Guard g; if (asleep) wake(); } l.ack(type, seq, 0); break; }
      if (asleep) { l.ack(type, seq, 0); break; }     // the display task may be drawing sleepImg
      static uint8_t *img = (uint8_t *)ps_malloc(EPD_BYTES);
      bool ok = img && n >= 2;
      if (ok && p[1] == 1) ok = unpack(p + 2, n - 2, img);
      else if (ok) { ok = n - 2 == EPD_BYTES; if (ok) memcpy(img, p + 2, EPD_BYTES); }
      if (ok) { Guard g; sleepImg = img; asleep = showSleep = true; focused = false; }
      l.ack(type, seq, ok ? 0 : 1);
      break;
    }
    case IDENTIFY: { Guard g; identify = dirty = true; } l.ack(type, seq, 0); break;
    case WIFI_SCAN:
      if (!l.usb) { l.ack(type, seq, 3); break; }
      if (!joining) {
        // The radio cannot scan while it keeps retrying a network it cannot reach.
        if (WiFi.status() != WL_CONNECTED) { WiFi.disconnect(); delay(100); }
        WiFi.scanDelete(); startScan();
      }
      scanWanted = true; scanSeq = seq;
      break;
    case WIFI_SET: {
      JsonDocument d;
      if (!l.usb) { l.ack(type, seq, 3); break; }
      if (deserializeJson(d, p, n)) { l.ack(type, seq, 1); break; }
      if (d["token"].is<const char *>()) { token = d["token"].as<String>(); prefs.putString("token", token); }
      if (d["name"].is<const char *>()) { deviceName = d["name"].as<String>(); prefs.putString("name", deviceName); }
      if (d["ssid"].is<const char *>()) {
        oldSsid = prefs.getString("ssid", ""); oldPass = prefs.getString("pass", "");
        prefs.putString("ssid", d["ssid"].as<String>()); prefs.putString("pass", d["pass"] | "");
        joinWifi(d["ssid"].as<String>(), d["pass"] | "");
        joining = true; joinStart = millis(); joinSeq = seq;
      } else l.ack(type, seq, 0);
      break;
    }
    case WIFI_FORGET:
      if (!l.usb) { l.ack(type, seq, 3); break; }
      prefs.remove("ssid"); prefs.remove("pass"); prefs.remove("token"); token = "";
      WiFi.disconnect(); l.ack(type, seq, 0);
      break;
    default: l.ack(type, seq, 1);
  }
}

static void pollWifi() {
  bool up = WiFi.status() == WL_CONNECTED;
  if (joining && (up || millis() - joinStart > 25000)) {
    joining = false;
    JsonDocument d;
    d["ok"] = up; d["ip"] = up ? WiFi.localIP().toString() : ""; d["port"] = TCP_PORT; d["status"] = (int)WiFi.status();
    if (!up) {   // keep the last network that worked
      prefs.putString("ssid", oldSsid); prefs.putString("pass", oldPass);
      joinWifi(oldSsid, oldPass);
    }
    sendJson(usb, WIFI_RESULT, joinSeq, d);
  }
  if (up && !netUp) {
    netUp = true;
    MDNS.end();
    if (MDNS.begin(hostName.c_str())) {
      MDNS.addService("inkdeck", "tcp", TCP_PORT);
      MDNS.addServiceTxt("inkdeck", "tcp", "id", hostName);
    }
    server.begin(); server.setNoDelay(true);
  } else if (!up && netUp) netUp = false;

  if (scanWanted) {
    if (scanDone || millis() - scanStart > 9000) {
      int r = max((int)WiFi.scanComplete(), 0);
      JsonDocument d; JsonArray a = d.to<JsonArray>();
      for (int i = 0; i < r && i < 40; i++) {
        JsonObject o = a.add<JsonObject>();
        o["ssid"] = WiFi.SSID(i); o["rssi"] = WiFi.RSSI(i); o["open"] = WiFi.encryptionType(i) == WIFI_AUTH_OPEN;
      }
      scanWanted = false; WiFi.scanDelete();
      sendJson(usb, SCAN_RESULT, scanSeq, d);
      String saved = prefs.getString("ssid", "");
      if (!up && !joining && saved.length()) WiFi.begin(saved.c_str(), prefs.getString("pass", "").c_str());
    }
  }
  if (!netUp) return;

  if (!pending) {
    pending = server.available();
    if (pending) {
      pending.setNoDelay(true);
      tcpPending.io = &pending; tcpPending.authed = false; tcpPending.reset();
      esp_fill_random(tcpPending.nonce, 16);
      tcpPending.send(CHALLENGE, 0, tcpPending.nonce, 16);
      pendingSince = millis();
    }
  } else {
    tcpPending.poll(onMessage);
    if (tcpPending.authed) {           // newest authenticated computer wins
      if (client) client.stop();
      client = pending; pending = WiFiClient();
      std::swap(tcp.buf, tcpPending.buf);
      tcp.io = &client; tcp.authed = true; tcp.reset(); tcpPending.io = nullptr; tcpPending.authed = false;
    } else if (!pending.connected() || millis() - pendingSince > 5000) { pending.stop(); pending = WiFiClient(); tcpPending.io = nullptr; }
  }
  if (tcp.io) {
    tcp.poll(onMessage);
    if (!client.connected()) { client.stop(); tcp.io = nullptr; tcp.authed = false; }
  }
}

// ---- tasks -----------------------------------------------------------------------------------
static void press(const char *name) {
  KeyEvent e = {"key", name, 0, 0, false};
  {
    Guard g;   // any key wakes it, and does nothing else
    if (asleep) { wake(); e = {"wake", nullptr, active, 0, false}; lastKey = millis(); }
  }
  if (e.name == nullptr) { xQueueSend(events, &e, 0); return; }
  auto is = [&](const char *k) { return !strcmp(name, k); };
  {
    Guard g;
    // Upside down, rolling the dial up turns it the board's "down" way.
    if (flip && (is("next") || is("prev"))) e.name = name = is("next") ? "prev" : "next";
    int n = max(sceneCount, 1), before = active;
    lastKey = millis();
    if (focused && !reachable()) setFocus(false);
    if (focused) {
      if (is("ok")) { setFocus(false); e.kind = "focus"; e.name = nullptr; }
      else if (is("next") || is("prev")) {
        int i = stepControl(findControl(), is("next") ? 1 : -1);
        if (i >= 0 && controls[i].id != selected) { selected = controls[i].id; dirty = true; }
        return;
      } else { e.kind = "control"; e.id = selected; e.on = is("home"); }
    } else if (is("ok") && reachable() && stepControl(-1, 1) >= 0) { setFocus(true); e.kind = "focus"; e.name = nullptr; }
    else if (is("next")) active = (active + 1) % n;
    else if (is("prev")) active = (active + n - 1) % n;
    else if (is("home")) active = 0;
    else if (is("exit")) { wantFull = true; dirty = true; }   // wipe ghosting
    if (active != before) { e.kind = "scene"; dirty = true; }
    e.scene = active;
  }
  xQueueSend(events, &e, 0);
}

static void keyTask(void *) {
  for (;;) {
    for (auto &k : keys) {
      bool low = digitalRead(k.pin) == LOW;
      if (low == k.down) { k.count = 0; continue; }
      if (++k.count >= 4) { k.down = low; k.count = 0; if (low) press(k.name); }
    }
    vTaskDelay(pdMS_TO_TICKS(asleep ? 20 : 4));
  }
}

static void dot(uint8_t *f, int x, int y, bool white) {
  if (x < 0 || y < 0 || x >= EPD_W || y >= EPD_H) return;
  uint8_t m = 0x80 >> (x & 7); uint8_t &b = f[y * EPD_STRIDE + (x >> 3)];
  if (white) b |= m; else b &= ~m;
}

static void drawOffline(uint8_t *f) {   // small crossed box, bottom right: data has stopped updating
  const int s = 15, x0 = EPD_W - s - 3, y0 = EPD_H - s - 3;
  for (int y = -2; y < s + 2; y++) for (int x = -2; x < s + 2; x++) {
    bool in = x >= 0 && y >= 0 && x < s && y < s;
    bool edge = in && (x < 2 || y < 2 || x >= s - 2 || y >= s - 2);
    bool cross = in && (abs(x - y) < 2 || abs(x + y - s + 1) < 2);
    dot(f, x0 + x, y0 + y, !(edge || cross));
  }
}

// A heavy ring round a whole widget; one row of a list is shown white on black instead.
static void drawFocus(uint8_t *f, const Control &c) {
  const int ring = 5, gap = 2, out = c.invert ? 0 : ring;
  int x0 = max(0, c.x - out), y0 = max(0, c.y - out);
  int x1 = min(EPD_W, c.x + c.w + out), y1 = min(EPD_H, c.y + c.h + out);
  for (int y = y0; y < y1; y++) for (int x = x0; x < x1; x++) {
    if (c.invert) { f[y * EPD_STRIDE + (x >> 3)] ^= 0x80 >> (x & 7); continue; }
    int d = min(min(x - x0, x1 - 1 - x), min(y - y0, y1 - 1 - y));
    if (d < ring + gap) dot(f, x, y, d >= ring);
  }
}

static void displayTask(void *) {
  static uint8_t *work = (uint8_t *)ps_malloc(EPD_BYTES);
  displayOk = work && epd::begin();
  int partials = 0;
  if (displayOk) displayOk = epd::show(BOOT_IMAGE, true, flip);
  for (;;) {
    bool nap, napShow, napFlip;
    { Guard g; nap = asleep; napShow = showSleep; showSleep = false; napFlip = flip; }
    if (nap) {
      if (napShow && displayOk) { displayOk = epd::show(sleepImg, true, napFlip); refreshes++; partials = 0; epd::sleep(); }
      vTaskDelay(pdMS_TO_TICKS(50));
      continue;
    }
    bool go = false, full = false, ident = false, fl = false;
    {
      Guard g;
      bool off = everContacted && silence() > OFFLINE_AFTER_MS;
      if (focused && (!reachable() || (int32_t)(millis() - lastKey) > (int32_t)FOCUS_IDLE_MS)) setFocus(false);
      if (off != offline) { offline = off; dirty = true; }
      if (dirty) {
        dirty = false;
        if (sceneReady[active]) { memcpy(work, scenes[active], EPD_BYTES); go = true; }
        else if (identify || wantFull) { memcpy(work, BOOT_IMAGE, EPD_BYTES); go = true; }
        full = wantFull; wantFull = false; ident = identify; identify = false; fl = flip;
        if (go && sceneReady[active] && focused) { int i = findControl(); if (i >= 0) drawFocus(work, controls[i]); }
        if (go && offline) drawOffline(work);
      }
      if (partials >= fullEvery) full = true;
    }
    if (!go || !work) { vTaskDelay(pdMS_TO_TICKS(15)); continue; }
    if (ident) {
      for (size_t i = 0; i < EPD_BYTES; i++) work[i] ^= 0xFF;
      epd::show(work, false, fl); delay(250);
      for (size_t i = 0; i < EPD_BYTES; i++) work[i] ^= 0xFF;
    }
    displayOk = epd::show(work, full, fl);
    refreshes++;
    partials = full ? 0 : partials + 1;
  }
}

void setup() {
  Serial.setRxBufferSize(16384);
  Serial.begin(230400);   /* 460800+ drops bytes through some hubs */
  Serial.setTimeout(20);
  lock = xSemaphoreCreateMutex();
  events = xQueueCreate(16, sizeof(KeyEvent));
  for (auto &k : keys) pinMode(k.pin, INPUT_PULLUP);

  prefs.begin("inkdeck");
  token = prefs.getString("token", "");
  deviceName = prefs.getString("name", "CrowPanel 5.79");
  fullEvery = prefs.getInt("full", 40); flip = prefs.getBool("flip", false);
  uint8_t m[6]; esp_efuse_mac_get_default(m);
  char h[24]; snprintf(h, sizeof h, "inkdeck-%02x%02x%02x", m[3], m[4], m[5]); hostName = h;

  usb.io = &Serial; usb.usb = usb.authed = true; usb.begin(); tcp.begin(); tcpPending.begin();

  WiFi.onEvent([](WiFiEvent_t, WiFiEventInfo_t) { scanDone = true; }, ARDUINO_EVENT_WIFI_SCAN_DONE);
  WiFi.persistent(false); WiFi.setHostname(hostName.c_str());
  WiFi.mode(WIFI_STA); WiFi.setAutoReconnect(true);
  String ssid = prefs.getString("ssid", "");
  if (ssid.length()) WiFi.begin(ssid.c_str(), prefs.getString("pass", "").c_str());

  xTaskCreatePinnedToCore(displayTask, "display", 8192, nullptr, 1, nullptr, 1);
  xTaskCreatePinnedToCore(keyTask, "keys", 6144, nullptr, 3, nullptr, 1);
}

void loop() {
  usb.poll(onMessage);
  pollWifi();
  KeyEvent e;
  while (xQueueReceive(events, &e, 0)) {
    if (!strcmp(e.kind, "control")) sendControl(e.id, e.on); else broadcast(e.kind, e.name, e.scene);
  }
  // Hibernating: slow the CPU and let the radio doze between beacons, staying on the network to hear "wake".
  static bool dozing = false;
  if (asleep != dozing) {
    dozing = asleep;
    setCpuFrequencyMhz(dozing ? 80 : 240);
    WiFi.setSleep(dozing ? WIFI_PS_MAX_MODEM : WIFI_PS_MIN_MODEM);
  }
  delay(dozing ? 20 : 2);
}
