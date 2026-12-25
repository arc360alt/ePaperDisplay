#!/bin/sh
# Builds dist/Inkdeck.app
set -e
cd "$(dirname "$0")/.."
cargo build --release -p inkdeck -p inkdeck-core --bin inkdeck --bin inkdeck-cli
T="${CARGO_TARGET_DIR:-target}/release"
A=dist/Inkdeck.app/Contents
mkdir -p $A/MacOS $A/Resources
cp "$T/inkdeck" "$T/inkdeck-cli" $A/MacOS/
[ -f packaging/icon.icns ] && cp packaging/icon.icns $A/Resources/
cat > $A/Info.plist <<P
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>Inkdeck</string>
<key>CFBundleIdentifier</key><string>app.inkdeck.Inkdeck</string>
<key>CFBundleExecutable</key><string>inkdeck</string>
<key>CFBundleIconFile</key><string>icon</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>1.0.0</string>
<key>CFBundleVersion</key><string>1</string>
<key>LSMinimumSystemVersion</key><string>12.0</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSLocalNetworkUsageDescription</key><string>Inkdeck sends your pages to the e-paper display over your local network.</string>
<key>NSBonjourServices</key><array><string>_inkdeck._tcp</string></array>
</dict></plist>
P
codesign --force --deep -s - dist/Inkdeck.app
echo "Built dist/Inkdeck.app"
