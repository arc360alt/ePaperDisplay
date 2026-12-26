// Driver for the CrowPanel 5.79" panel: 792x272, two cascaded SSD1683 controllers.
// Image format everywhere in the firmware: 99 bytes per row, MSB = leftmost, 1 = white.
#pragma once
#include <Arduino.h>

static const int EPD_W = 792, EPD_H = 272, EPD_STRIDE = 99;
static const size_t EPD_BYTES = EPD_STRIDE * EPD_H;

namespace epd {
bool begin();
// Full refresh: flashes, removes ghosting (~2 s). Partial: only changed pixels move (~0.5 s).
// Returns false if the panel never released BUSY.
bool show(const uint8_t *image, bool full, bool flip);
// Deep sleep and panel power off. The glass keeps its picture; the next show() powers it up again.
void sleep();
}
