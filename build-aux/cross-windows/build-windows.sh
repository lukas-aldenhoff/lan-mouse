#!/usr/bin/env bash
# Cross-compile lan-mouse (with GTK) for Windows from Linux/WSL and bundle it.
# Usage: build-windows.sh [path-to-lan-mouse-checkout] [output-dir]
set -euo pipefail

TOOLS="$(cd "$(dirname "$0")" && pwd)"
SRC="$(realpath "${1:-$TOOLS/../..}")"
OUT="$(realpath -m "${2:-$SRC/target/windows-dist}")"
SYSROOT="$SRC/target/msys2-sysroot"
TARGET=x86_64-pc-windows-gnu

if [ ! -d "$SYSROOT/ucrt64" ]; then
    python3 -I "$TOOLS/fetch-msys2.py" "$SYSROOT" gtk4 libadwaita
fi

export PKG_CONFIG_ALLOW_CROSS=1
export PKG_CONFIG_SYSROOT_DIR_x86_64_pc_windows_gnu="$SYSROOT"
export PKG_CONFIG_LIBDIR_x86_64_pc_windows_gnu="$SYSROOT/ucrt64/lib/pkgconfig:$SYSROOT/ucrt64/share/pkgconfig"
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc

cargo build --release --target "$TARGET" --manifest-path "$SRC/Cargo.toml"

# Bundle: exe + every DLL it (transitively) needs from the sysroot, plus GTK runtime data.
rm -rf "$OUT" && mkdir -p "$OUT"
cp "$SRC/target/$TARGET/release/lan-mouse.exe" "$OUT/"
python3 -I "$TOOLS/bundle-dlls.py" "$OUT/lan-mouse.exe" "$SYSROOT/ucrt64/bin" "$OUT"
mkdir -p "$OUT/share/glib-2.0" "$OUT/lib"
cp -r "$SYSROOT/ucrt64/share/glib-2.0/schemas" "$OUT/share/glib-2.0/"
glib-compile-schemas "$OUT/share/glib-2.0/schemas"
cp -r "$SYSROOT/ucrt64/share/icons" "$OUT/share/" 2>/dev/null || true
cp -r "$SYSROOT/ucrt64/lib/gdk-pixbuf-2.0" "$OUT/lib/" 2>/dev/null || true
cp "$TOOLS/install-send-to.ps1" "$OUT/"
echo "bundle ready in $OUT"
