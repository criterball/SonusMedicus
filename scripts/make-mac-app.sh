#!/bin/bash
# On a Mac: builds SonusMedicus.app, universal (Apple + Intel processors), ad-hoc signed, and a .dmg of it.
# Usage: scripts/make-mac-app.sh [OUT_DIR]   (default: dist/mac). Needs Rust with both apple-darwin targets and the command line tools.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="${1:-$ROOT/dist/mac}"; mkdir -p "$OUT"; OUT="$(cd "$OUT" && pwd)"
T="$ROOT/app/target/mac-dist"; APP="$OUT/SonusMedicus.app"
VERSION="$(grep -m1 '^version' "$ROOT/app/Cargo.toml" | tr -d '\r' | cut -d'"' -f2)"
export MACOSX_DEPLOYMENT_TARGET=11.0
# No home-folder or build paths inside the published program, neither from Rust nor from C code.
export RUSTFLAGS="--remap-path-prefix=$HOME=/home --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=$ROOT=/src"
export CFLAGS="-ffile-prefix-map=$HOME=/home"
for t in aarch64-apple-darwin x86_64-apple-darwin; do
    (cd "$ROOT/app" && CARGO_TARGET_DIR="$T" cargo build --release --target "$t")
done
rm -rf "$APP"; mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
BIN="$(sed -n 's/^name = "\(.*\)".*/\1/p' "$ROOT/app/Cargo.toml" | tail -1)"
[ -f "$T/x86_64-apple-darwin/release/SonusMedicus" ] && BIN=SonusMedicus
lipo -create "$T/aarch64-apple-darwin/release/$BIN" "$T/x86_64-apple-darwin/release/$BIN" -output "$APP/Contents/MacOS/SonusMedicus"
W="$(mktemp -d)"; I="$W/AppIcon.iconset"; mkdir -p "$I"
for s in 16 32 128 256; do sips -z $s $s "$ROOT/app/assets/icon_256.png" --out "$I/icon_${s}x${s}.png" >/dev/null; done
for s in 16 32 128; do d=$((s * 2)); sips -z $d $d "$ROOT/app/assets/icon_256.png" --out "$I/icon_${s}x${s}@2x.png" >/dev/null; done
iconutil -c icns "$I" -o "$APP/Contents/Resources/AppIcon.icns"
USE="SonusMedicus opens and saves the sound files you choose in this folder."
cat > "$APP/Contents/Info.plist" <<PL
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>SonusMedicus</string>
  <key>CFBundleDisplayName</key><string>SonusMedicus</string>
  <key>CFBundleIdentifier</key><string>io.github.criterball.sonusmedicus</string>
  <key>CFBundleExecutable</key><string>SonusMedicus</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSMicrophoneUsageDescription</key><string>SonusMedicus shows the loudness of your microphones in its Record window and records the ones you tick. Nothing leaves this Mac.</string>
  <key>NSAudioCaptureUsageDescription</key><string>SonusMedicus can record what this Mac plays, if you tick it in the Record window. Nothing leaves this Mac.</string>
  <key>NSDesktopFolderUsageDescription</key><string>$USE</string>
  <key>NSDocumentsFolderUsageDescription</key><string>$USE</string>
  <key>NSDownloadsFolderUsageDescription</key><string>$USE</string>
  <key>NSRemovableVolumesUsageDescription</key><string>$USE</string>
  <key>NSNetworkVolumesUsageDescription</key><string>$USE</string>
</dict>
</plist>
PL
plutil -lint "$APP/Contents/Info.plist" >/dev/null
codesign --force -s - "$APP"; codesign -v "$APP"
if strings -a "$APP/Contents/MacOS/SonusMedicus" | grep "/Users/" | head -3 | grep .; then echo "ERROR: a /Users/ path is inside the program" >&2; exit 1; fi
# What a Mac user expects: the app, the Applications folder to drag it onto, and the papers in a folder of their own.
D="$W/dmg"; mkdir -p "$D/Documents"; cp -R "$APP" "$D/"; ln -s /Applications "$D/Applications"
cp "$ROOT/README.md" "$ROOT"/app/licences/*.txt "$ROOT/LICENSE" "$D/Documents/"
cat > "$D/How to install.txt" <<'TXT'
1. Drag SonusMedicus onto the Applications folder in this window.
2. Start it from Applications. macOS says that it cannot check the app, because it is not signed by Apple. Press "Done".
3. Open System Settings, Privacy & Security, scroll down and press "Open Anyway". This is needed only once.
   (macOS 11 to 14: right-click the app, choose "Open", then "Open" again.)

Use it at your own risk: early version, no warranty. Keep backups.
TXT
DMG="$OUT/SonusMedicus-$VERSION-macOS.dmg"; rm -f "$DMG"
# HFS+: readable on every macOS.
hdiutil create -quiet -volname "SonusMedicus $VERSION" -srcfolder "$D" -fs HFS+ -format UDZO "$DMG"
hdiutil verify -quiet "$DMG"
# The way a user goes: open it, drag the app out, start it.
V="$W/open"; mkdir -p "$V" "$W/Applications"; hdiutil attach -quiet -nobrowse -readonly -mountpoint "$V" "$DMG"
[ "$(readlink "$V/Applications")" = /Applications ]; cp -R "$V/SonusMedicus.app" "$W/Applications/"; hdiutil detach -quiet "$V"
codesign --verify --deep --strict "$W/Applications/SonusMedicus.app"
"$W/Applications/SonusMedicus.app/Contents/MacOS/SonusMedicus" --version
rm -rf "$W"
lipo -info "$APP/Contents/MacOS/SonusMedicus"; echo "OK $VERSION"
