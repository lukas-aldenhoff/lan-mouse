#!/usr/bin/env bash
# Build this checkout and install it as the system's lan-mouse:
# binary in /usr/local/bin, app icon, desktop entry, firewalld service and
# the Nautilus "Send to" script. Run from anywhere inside the checkout.
#
# Usage: build-aux/linux/install.sh [--no-build]
#        PREFIX=~/.local SUDO= build-aux/linux/install.sh   (without root)
set -euo pipefail

repo="$(cd "$(dirname "$0")/../.." && pwd)"
prefix="${PREFIX:-/usr/local}"
sudo="${SUDO-sudo}" # SUDO= to install into a prefix you can write to
bin="$prefix/bin/lan-mouse"

# a packaged lan-mouse (pacman/AUR) would compete with this one
if command -v pacman >/dev/null; then
    if owner=$(pacman -Qqo /usr/bin/lan-mouse 2>/dev/null); then
        echo "lan-mouse is installed as package '$owner' (/usr/bin/lan-mouse)." >&2
        echo "Remove it first so only this build is used:  sudo pacman -R $owner" >&2
        exit 1
    fi
fi

if [ "${1:-}" != "--no-build" ]; then
    cargo build --release --manifest-path "$repo/Cargo.toml"
fi

echo "installing to $prefix"
$sudo install -Dm755 "$repo/target/release/lan-mouse" "$bin"
$sudo install -Dm644 "$repo/lan-mouse-gtk/resources/de.feschber.LanMouse.svg" \
    "$prefix/share/icons/hicolor/scalable/apps/de.feschber.LanMouse.svg"
$sudo install -Dm644 "$repo/de.feschber.LanMouse.desktop" \
    "$prefix/share/applications/de.feschber.LanMouse.desktop"
command -v gtk-update-icon-cache >/dev/null &&
    $sudo gtk-update-icon-cache -q "$prefix/share/icons/hicolor/" 2>/dev/null || true

if [ -d /etc/firewalld ]; then
    # UDP for input, TCP for clipboard and file transfer
    $sudo install -Dm644 "$repo/firewall/lan-mouse.xml" /etc/firewalld/services/lan-mouse.xml
    command -v firewall-cmd >/dev/null && $sudo firewall-cmd -q --reload || true
fi

"$repo/build-aux/linux/install-send-to.sh" "$bin" >/dev/null
echo "installed $bin: $("$bin" --version 2>/dev/null | grep -E '^lan-mouse|^commit' | paste -sd' ')"

# autostart pointing at another binary would keep running the old version
echo
echo "How lan-mouse is started on login (check these use $bin or plain 'lan-mouse'):"
found=0
for f in "${XDG_CONFIG_HOME:-$HOME/.config}"/niri/*.kdl "${XDG_CONFIG_HOME:-$HOME/.config}"/autostart/*.desktop; do
    [ -f "$f" ] && grep -Hn "lan-mouse" "$f" && found=1
done
units=$(systemctl --user list-unit-files 2>/dev/null | grep -i "lan-mouse" || true)
if [ -n "$units" ]; then
    echo "$units"
    systemctl --user cat lan-mouse.service 2>/dev/null | grep -n "ExecStart" || true
    found=1
fi
[ "$found" = 1 ] || echo "  (nothing found: lan-mouse is not autostarted)"
echo
echo "Restart lan-mouse to run the new version."
