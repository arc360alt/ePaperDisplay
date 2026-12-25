# Linux notes

Build packages (Debian/Ubuntu):

    sudo apt install build-essential cmake pkg-config libudev-dev libxkbcommon-x11-dev libwayland-dev libfontconfig-dev libxcb1-dev libssl-dev

Serial access: `sudo usermod -aG dialout $USER`, then log in again. On Arch the group is `uucp`.

If the display never appears as a port, the `brltty` package may be claiming the CH340 chip. Remove it, or blacklist 1a86:7523 in its udev rules.
