#!/bin/sh
# Release build of the 64-bit exes for dist / releases: static C runtime (no VCRUNTIME140.dll), local paths
# remapped out of the exe, then checked: no private path, and no import of a DLL a clean Windows may lack.
# Output: app/target-dist/release/SonusMedicus.exe
set -e
here=$(cd "$(dirname "$0")" && pwd)
cd "$here/../app"
ws=$(cd ../.. && pwd -W | tr / '\\')
# The Microsoft toolchain (the PC's own Rust), NOT scripts/env.sh's gnu one: that exe needs api-ms-win-crt-* DLLs.
rustc -vV | grep -q '^host: x86_64-pc-windows-msvc' || { echo "wrong compiler: run this in a fresh Git Bash without scripts/env.sh"; exit 1; }
cargo_home=$(cygpath -w "${CARGO_HOME:-$USERPROFILE/.cargo}")
rustup_home=$(cygpath -w "${RUSTUP_HOME:-$USERPROFILE/.rustup}")
export CARGO_TERM_PROGRESS_WHEN=never
export RUSTFLAGS="-C target-feature=+crt-static --remap-path-prefix=$cargo_home=cargo --remap-path-prefix=$rustup_home=rust \
--remap-path-prefix=$ws=ws --remap-path-prefix=$ws\\031_2026_12_31_Sound_Editor\\app=app --remap-path-prefix=$ws\\tools\\rust\\cargo\\registry\\src=cargo"
# SE_TARGET_DIR: build somewhere else (a faster disk).
T="${SE_TARGET_DIR:-target-dist}"
# Generated code carries the build folder's own path (both slash styles).
mkdir -p "$T"; tw=$(cd "$T" && pwd -W)
export RUSTFLAGS="$RUSTFLAGS --remap-path-prefix=$tw=build --remap-path-prefix=$(echo "$tw" | tr / '\\')=build"
CARGO_TARGET_DIR="$T" cargo build --release "$@"
# Names that must not end up in the exe: this machine's workspace folder, computer name and user folder name, plus any extra
# ones in the git-ignored scripts/local.env (SE_PRIVATE_PATTERNS="a|b").
[ -f "$here/local.env" ] && . "$here/local.env"
private="$(basename "$(cd "$here/../.." && pwd)")|${COMPUTERNAME:-no-computer-name}|$(basename "${USERPROFILE:-no-user-folder}" | sed "s|\\.|\\\\.|g")${SE_PRIVATE_PATTERNS:+|$SE_PRIVATE_PATTERNS}"
od=$(ls "$here"/../../tools/mingw64/bin/objdump.exe 2>/dev/null || true)
for f in "$T/release/SonusMedicus.exe"; do
  n=$(grep -a -c -i -E "$private" "$f" || true)
  [ "$n" = 0 ] || { echo "PRIVATE PATH in $f ($n)"; exit 1; }
  if [ -n "$od" ]; then
    bad=$("$od" -p "$f" | grep "DLL Name" | grep -i -E 'vcruntime|msvcp|api-ms-win-crt|virtdisk' || true)
    [ -z "$bad" ] || { echo "$f imports a DLL that may be missing:$bad"; exit 1; }
  fi
  echo "OK $f"
done
