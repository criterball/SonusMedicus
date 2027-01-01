#!/bin/bash
# On Linux: builds SonusMedicus and packs it as .deb and AppImage.
#   scripts/make-linux.sh [OUT_DIR] [APPIMAGETOOL]      (default: dist/linux, appimagetool)
# Needs Rust, a C++ compiler, libasound2-dev, dpkg-dev, desktop-file-utils and appimagetool (https://github.com/AppImage/appimagetool).
set -euo pipefail; umask 022
root=$(cd "$(dirname "$0")/.." && pwd); out=${1:-$root/dist/linux}; tool=${2:-appimagetool}
mkdir -p "$out"; out=$(cd "$out" && pwd); cd "$root/app"
ver=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1 | tr -d '\r'); arch=$(dpkg --print-architecture)
# No home folder or build paths inside the published program. The last one that fits counts: from general to exact.
export RUSTFLAGS="--remap-path-prefix=$HOME=/home --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=$root=/src"
export CFLAGS="-ffile-prefix-map=$HOME=/home"
cargo build --release --locked
stage=$(mktemp -d); trap 'rm -rf "$stage"' EXIT
exe=$stage/sonusmedicus; cp "${CARGO_TARGET_DIR:-target}/release/SonusMedicus" "$exe"; strip "$exe"
if grep -aqF -e "$HOME/" -e "$root" "$exe"; then echo "A local path is still inside the program" >&2; exit 1; fi
desktop-file-validate "$root/linux/sonusmedicus.desktop"

put() {
  install -Dm755 "$exe" "$1/usr/bin/sonusmedicus"
  install -Dm644 "$root/linux/sonusmedicus.desktop" "$1/usr/share/applications/sonusmedicus.desktop"
  install -Dm644 assets/icon_256.png "$1/usr/share/icons/hicolor/256x256/apps/sonusmedicus.png"
  install -Dm644 assets/icon.svg "$1/usr/share/icons/hicolor/scalable/apps/sonusmedicus.svg"
  install -Dm644 licences/THIRD-PARTY.txt "$1/usr/share/doc/sonusmedicus/THIRD-PARTY.txt"
}

d=$stage/deb; put "$d"; doc=$d/usr/share/doc/sonusmedicus; mkdir -p "$d/DEBIAN"; gzip -9n "$doc/THIRD-PARTY.txt"
cat > "$doc/copyright" <<C
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: SonusMedicus
Source: https://github.com/criterball/SonusMedicus
Comment: Made with Claude (Anthropic). Libraries and fonts: see THIRD-PARTY.txt.gz.

Files: *
Copyright: 2026-2027 criterball
License: GPL-3+
 This program is free software: you can redistribute it and/or modify it under
 the terms of the GNU General Public License as published by the Free Software
 Foundation, either version 3 of the License, or (at your option) any later
 version. It comes without any warranty: use it at your own risk.
 .
 The full text is in /usr/share/common-licenses/GPL-3.
C
printf 'sonusmedicus (%s) unstable; urgency=low\n\n  * See https://github.com/criterball/SonusMedicus/releases\n\n -- criterball <81197639+criterball@users.noreply.github.com>  %s\n' "$ver" "$(date -R)" | gzip -9n > "$doc/changelog.gz"
mkdir "$stage/debian"; printf 'Source: sonusmedicus\n\nPackage: sonusmedicus\nArchitecture: any\n' > "$stage/debian/control"
needs=$(cd "$stage" && dpkg-shlibdeps -O deb/usr/bin/sonusmedicus 2>/dev/null | sed -n 's/^shlibs:Depends=//p')
cat > "$d/DEBIAN/control" <<C
Package: sonusmedicus
Version: $ver
Section: sound
Priority: optional
Architecture: $arch
Installed-Size: $(du -sk "$d/usr" | cut -f1)
Depends: $needs, libgl1, libegl1, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxkbcommon0, libxkbcommon-x11-0, ca-certificates
Recommends: pipewire-pulse | pulseaudio, xdg-desktop-portal, ffmpeg, xdg-utils
Maintainer: criterball <81197639+criterball@users.noreply.github.com>
Homepage: https://github.com/criterball/SonusMedicus
Description: sound editor for complete beginners and experts
 SonusMedicus records microphones, single programs and everything the computer
 plays, cuts, repairs and improves sound, splits long recordings into songs, and
 opens and saves many kinds of sound files, old ones included.
 .
 It is an early version: use it at your own risk and keep copies of your files.
C
find "$d" -type d -exec chmod 755 {} +
dpkg-deb --root-owner-group --build "$d" "$out/sonusmedicus_${ver}_$arch.deb" >/dev/null

a=$stage/SonusMedicus.AppDir; put "$a"; install -Dm644 "$root/LICENSE" "$a/usr/share/doc/sonusmedicus/LICENSE"
cp "$root/linux/sonusmedicus.desktop" "$a/"; cp assets/icon_256.png "$a/sonusmedicus.png"; ln -s usr/bin/sonusmedicus "$a/AppRun"
ARCH=$(uname -m) APPIMAGE_EXTRACT_AND_RUN=1 "$tool" --no-appstream "$a" "$out/SonusMedicus-$ver-$(uname -m).AppImage" >/dev/null 2>&1
echo "needs glibc $(objdump -T "$exe" | grep -o 'GLIBC_[0-9.]*' | sort -Vu | tail -1)"; ls -l "$out"
