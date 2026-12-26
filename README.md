# Inkdeck

Design pages for the Elecrow CrowPanel ESP32-S3 5.79" e-paper display (792 × 272) by dragging widgets onto it. Flip between pages with the dial on the device.

## Run it

Needs Rust 1.100 or newer (`rustup` picks it up from `rust-toolchain.toml`).

    cargo run --release -p inkdeck          # the app
    packaging/macos.sh                      # builds dist/Inkdeck.app

On Linux, see `packaging/linux.md` first. `.github/workflows/build.yml` builds for Windows and Linux. Pushing a tag such as `v1.0.0` runs `.github/workflows/release.yml`, which publishes both as a GitHub release.

On first start the setup window finds the display on USB, installs the firmware, joins Wi-Fi and pairs the two. After that the cable is only needed for power.

## How it works

The computer draws every page and sends finished black-and-white images to the display, which stores up to 16 of them. So the preview matches the panel pixel for pixel, the dial is instant, and pages stay available when the computer is off. Live data stops updating then, and the display marks the page with a small crossed box after three minutes.

| Control | Does |
| --- | --- |
| Dial up / down | previous / next scene |
| Dial press | control the scene (below), or fetch fresh data and redraw fully if it has nothing to control |
| Home | first scene |
| Exit | full refresh, clears ghosting |

If the USB port is in the way, stand the display the other way up and set Settings → Display → Orientation to "Upside down". The picture turns over and the dial direction follows.

To save battery when you are not using it, press Hibernate in Settings → Power. The display leaves a "Hibernating" screen up, switches the panel off and only listens for a signal to wake. Turn on, in the same place, or any button on the display, brings it back.

### Controlling Home Assistant from the display

On a scene with an "On / off", "Thermostat" or "Entity list" widget, press the dial to start controlling it. The selected item gets a heavy border, or turns white on black in a list.

| Control | Does |
| --- | --- |
| Dial up / down | previous / next item |
| Home | on, open, unlock, play, run, or one step warmer |
| Exit | off, close, lock, pause, or one step cooler |
| Dial press | back to switching scenes |

It also ends after a minute without a key press. The computer makes the change, so Inkdeck has to be running and connected. If Home Assistant refuses, the display says so for a few seconds. To make a widget read-only, set "Control from the display" to Off. Anyone who can reach the display can use its controls, so consider that for locks and garage doors.

In the app: drag to move, drag handles to resize. Hold Alt to ignore snapping, Shift to move in a straight line. Arrow keys nudge by 1 pixel, with Shift by 8. `[` and `]` change stacking. Undo, redo, copy, paste and duplicate use the usual keys.

`inkdeck-cli run` keeps the display updated without a window. Run `inkdeck-cli` alone for the other commands. Don't run it and the app at the same time.

## Data sources

- Computer: read locally. GPU load and temperatures depend on what the system exposes.
- Music: the system's own media session (macOS Now Playing, Windows media controls, Linux MPRIS).
- Weather, air quality, city search: Open-Meteo, no account needed.
- Home Assistant: its REST API with a long-lived token.
- Crypto: CoinGecko. Repositories: GitHub. Headlines: any RSS or Atom feed.
- Command output: runs the command you typed, on this computer, every 30 seconds.

A source is contacted only when a widget uses it.

## Security

Pairing happens over USB. On Wi-Fi the display accepts only the paired computer, which proves it holds the shared key without sending it. Button presses that switch things are signed with the same key, so another device cannot fake or replay them. The images themselves are not encrypted, so anyone able to monitor your network could read what is on the display. Wi-Fi passwords live on the display. The Home Assistant token is in the settings file (`inkdeck/project.json` in your user configuration folder), readable only by your account on macOS and Linux.

## Firmware

Source is in `firmware/` (PlatformIO, Arduino core). `firmware/build.sh` rebuilds it and copies it to `assets/firmware`, where the app embeds it.

To put back whatever was on a board before, use a backup made with `esptool read-flash`:

    esptool --port PORT write-flash 0 backup/original-flash-8MB.bin

Some USB hubs corrupt this board's serial link above 230400 baud when reading, so add `--baud 230400` for backups.

## Licences of bundled files

Inter (OFL) and Material Icons (Apache 2.0); see `assets/fonts`. The text field is adapted from GPUI's example (Apache 2.0).
