#!/usr/bin/env bash
# Adds "Send to other computer (Lan Mouse)" to Nautilus' right-click
# Scripts menu and prints a keybinding for yazi.
#
# Usage: build-aux/linux/install-send-to.sh [path/to/lan-mouse]
#        build-aux/linux/install-send-to.sh --uninstall
set -euo pipefail

script_dir="${XDG_DATA_HOME:-$HOME/.local/share}/nautilus/scripts"
script="$script_dir/Send to other computer (Lan Mouse)"

if [ "${1:-}" = "--uninstall" ]; then
    rm -f "$script"
    echo "removed $script"
    exit 0
fi

# find the lan-mouse binary: argument, PATH, or this checkout's release build
repo="$(cd "$(dirname "$0")/../.." && pwd)"
bin="${1:-$(command -v lan-mouse || echo "$repo/target/release/lan-mouse")}"
bin="$(realpath "$bin")"
[ -x "$bin" ] || { echo "lan-mouse binary not found: $bin (build it or pass its path)" >&2; exit 1; }

mkdir -p "$script_dir"
cat > "$script" <<SCRIPT
#!/usr/bin/env bash
# Installed by lan-mouse build-aux/linux/install-send-to.sh
# Nautilus passes the selected local files newline-separated.
mapfile -t files < <(printf '%s' "\${NAUTILUS_SCRIPT_SELECTED_FILE_PATHS:-}" | sed '/^\$/d')
[ \${#files[@]} -gt 0 ] || files=("\$@")
if out=\$("$bin" send "\${files[@]}" 2>&1); then
    notify-send -i document-send "Lan Mouse" "Sending \${#files[@]} file(s) to the other computer"
else
    notify-send -u critical -i dialog-error "Lan Mouse: send failed" "\$(printf '%s' "\$out" | tail -n 3)"
fi
SCRIPT
chmod +x "$script"
echo "installed: $script"
echo "  -> $bin"
cat <<YAZI

For yazi, add to ~/.config/yazi/keymap.toml (sends the selection, or the
hovered file; change the key if it clashes with your bindings):

[[mgr.prepend_keymap]]
on   = [ "c", "s" ]
run  = 'shell -- "$bin" send "\$@"'
desc = "Send to other computer (Lan Mouse)"
YAZI
