#!/bin/sh
# Remove Tessera the program. Your library is left exactly where it is.
#
#   ~/.local/opt/tessera/uninstall.sh
#
# The library — database, previews, received photos, this hub's key — is not
# the program, and is not removed. It is the one thing here you cannot get
# back by downloading again. To delete it too, remove the folder this prints.

set -eu

PREFIX="${TESSERA_PREFIX:-$HOME/.local/opt/tessera}"
APPS="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
ICONS="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor"
UNITS="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
DATA="${TESSERA_DATA:-${XDG_DATA_HOME:-$HOME/.local/share}/tessera}"

if [ -x "$PREFIX/tessera" ]; then
    "$PREFIX/tessera" stop >/dev/null 2>&1 || true
fi
if command -v systemctl >/dev/null 2>&1 && [ -f "$UNITS/tessera.service" ]; then
    systemctl --user disable tessera.service >/dev/null 2>&1 || true
    rm -f "$UNITS/tessera.service"
    systemctl --user daemon-reload >/dev/null 2>&1 || true
fi
rm -f "${XDG_CONFIG_HOME:-$HOME/.config}/autostart/tessera.desktop"
rm -f "$APPS/tessera.desktop" "$ICONS/256x256/apps/tessera.png" "$ICONS/scalable/apps/tessera.svg"
if [ "$(readlink -f "$HOME/.local/bin/tessera" 2>/dev/null)" = "$PREFIX/tessera" ]; then
    rm -f "$HOME/.local/bin/tessera"
fi
rm -rf "$PREFIX"

echo "Tessera is uninstalled."
echo "Your library is still in $DATA — delete that folder yourself if you want it gone."
