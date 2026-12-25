#!/bin/sh
# Rebuilds the firmware and copies it to where the app embeds it. Needs PlatformIO (`pip install platformio`).
set -e
cd "$(dirname "$0")"
${PIO:-pio} run
B=.pio/build/crowpanel579
D=../assets/firmware
mkdir -p $D
cp $B/bootloader.bin $B/partitions.bin $B/firmware.bin $D/
cp "${PLATFORMIO_CORE_DIR:-$HOME/.platformio}/packages/framework-arduinoespressif32/tools/partitions/boot_app0.bin" $D/
ls -l $D
