#!/bin/bash
# On a Mac: makes an installer (.pkg) from the finished SonusMedicus.app. Usage: scripts/make-mac-pkg.sh [OUT_DIR]   (default: dist/mac)
# Run scripts/make-mac-app.sh first. Not signed: that needs a paid Apple account.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"; OUT="$(cd "${1:-$ROOT/dist/mac}" && pwd)"; APP="$OUT/SonusMedicus.app"
ID=io.github.criterball.sonusmedicus
VERSION="$(/usr/libexec/PlistBuddy -c 'Print CFBundleShortVersionString' "$APP/Contents/Info.plist")"
W="$(mktemp -d)"; trap 'rm -rf "$W"' EXIT
mkdir -p "$W/root" "$W/pages"; cp -R "$APP" "$W/root/"; xattr -cr "$W/root"
codesign --verify --deep --strict "$W/root/SonusMedicus.app"
# The app always goes to Applications, never over another copy the system happens to know.
pkgbuild --analyze --root "$W/root" "$W/parts.plist" >/dev/null
/usr/libexec/PlistBuddy -c 'Set :0:BundleIsRelocatable false' "$W/parts.plist"
pkgbuild --quiet --root "$W/root" --component-plist "$W/parts.plist" --identifier "$ID" --version "$VERSION" --install-location /Applications "$W/app.pkg"
cp "$ROOT/LICENSE" "$W/pages/license.txt"
page() { printf '<!DOCTYPE html><html><head><meta charset="utf-8"><style>body{font:13px -apple-system,sans-serif;line-height:1.45}</style></head><body>%s</body></html>' "$2" > "$W/pages/$1.html"; }
page welcome "<h2>SonusMedicus $VERSION</h2><p>A sound editor for complete beginners and for experts.</p><p><b>Use it at your own risk.</b> Data may be lost, and your computer could be damaged. This is an early version, without any warranty and without support. Keep backups, and work on copies.</p><p>Only the app itself is installed, nothing else. To remove it later, drag it from Applications to the Bin.</p>"
page done "<h2>SonusMedicus is installed</h2><p>You find it in the Applications folder. If you chose to install it only for yourself, that is the Applications folder inside your home folder.</p><p>macOS asks once whether the app may use the microphone and record the sound of the computer.</p><p>Made with Claude (Anthropic).</p>"
cat > "$W/dist.xml" <<X
<?xml version="1.0" encoding="utf-8"?>
<installer-gui-script minSpecVersion="2">
  <title>SonusMedicus $VERSION</title>
  <options customize="never" require-scripts="false" hostArchitectures="x86_64,arm64"/>
  <domains enable_anywhere="false" enable_currentUserHome="true" enable_localSystem="true"/>
  <allowed-os-versions><os-version min="11.0"/></allowed-os-versions>
  <welcome file="welcome.html" mime-type="text/html"/>
  <license file="license.txt" mime-type="text/plain"/>
  <conclusion file="done.html" mime-type="text/html"/>
  <choices-outline><line choice="app"/></choices-outline>
  <choice id="app" title="SonusMedicus"><pkg-ref id="$ID"/></choice>
  <pkg-ref id="$ID" version="$VERSION">app.pkg</pkg-ref>
</installer-gui-script>
X
PKG="$OUT/SonusMedicus-$VERSION-macOS.pkg"; rm -f "$PKG"
productbuild --quiet --distribution "$W/dist.xml" --resources "$W/pages" --package-path "$W" "$PKG"
pkgutil --payload-files "$PKG" | head -8
ls -l "$PKG"; echo "OK $VERSION"
