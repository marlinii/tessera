#!/bin/sh
# Install Tessera for this user — no root, nothing outside your home folder.
#
#   ./install.sh               install, and add Tessera to the applications menu
#   ./install.sh --autostart   …and start it whenever you log in
#
# Installs to ~/.local/opt/tessera, puts `tessera` on your PATH through
# ~/.local/bin, and adds a menu entry. Installing over an older copy keeps
# your library exactly as it is; only the program is replaced.

set -eu

HERE=$(dirname "$(readlink -f "$0")")
PREFIX="${TESSERA_PREFIX:-$HOME/.local/opt/tessera}"
BINDIR="$HOME/.local/bin"
APPS="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
ICONS="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor"
UNITS="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
AUTOSTART=0

for arg in "$@"; do
    case "$arg" in
        --autostart) AUTOSTART=1 ;;
        -h | --help)
            sed -n '2,11p' "$0" | sed 's/^# \{0,1\}//'
            exit 0
            ;;
        *)
            echo "Unknown option: $arg" >&2
            exit 2
            ;;
    esac
done

if [ "$(readlink -f "$HERE")" = "$(readlink -f "$PREFIX" 2>/dev/null || echo)" ]; then
    echo "Run this from the unpacked download, not from the installed copy." >&2
    exit 2
fi

# A running copy is stopped first and started again after, so an upgrade
# does not leave the old program serving the new one's files.
was_running=0
if [ -x "$PREFIX/tessera" ] && "$PREFIX/tessera" status >/dev/null 2>&1; then
    was_running=1
    "$PREFIX/tessera" stop
fi

mkdir -p "$PREFIX" "$BINDIR" "$APPS" "$ICONS/256x256/apps" "$ICONS/scalable/apps"
# Replace the program wholesale — a file dropped from a newer release must
# not linger from an older one. The library is not in here; it never was.
rm -rf "$PREFIX.new"
mkdir -p "$PREFIX.new"
cp -R "$HERE/bin" "$HERE/share" "$HERE/tessera" "$HERE/uninstall.sh" \
    "$HERE/README.txt" "$HERE/LICENSE" "$HERE/licenses" "$HERE/VERSION" "$PREFIX.new/"
rm -rf "$PREFIX"
mv "$PREFIX.new" "$PREFIX"

ln -sf "$PREFIX/tessera" "$BINDIR/tessera"
cp "$HERE/share/tessera.png" "$ICONS/256x256/apps/tessera.png"
cp "$HERE/share/tessera.svg" "$ICONS/scalable/apps/tessera.svg"
sed "s|@PREFIX@|$PREFIX|g" "$HERE/share/tessera.desktop.in" > "$APPS/tessera.desktop"
chmod +x "$APPS/tessera.desktop"
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$APPS" >/dev/null 2>&1 || true
command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -q "$ICONS" >/dev/null 2>&1 || true

if [ "$AUTOSTART" -eq 1 ]; then
    if command -v systemctl >/dev/null 2>&1 && systemctl --user show-environment >/dev/null 2>&1; then
        mkdir -p "$UNITS"
        sed "s|@PREFIX@|$PREFIX|g" "$HERE/share/tessera.service.in" > "$UNITS/tessera.service"
        systemctl --user daemon-reload
        systemctl --user enable tessera.service >/dev/null 2>&1
        echo "Tessera will start whenever you log in."
    else
        # No user systemd (some desktops, some containers): the desktop's own
        # autostart does the same job.
        mkdir -p "${XDG_CONFIG_HOME:-$HOME/.config}/autostart"
        sed "s|@PREFIX@|$PREFIX|g" "$HERE/share/tessera-autostart.desktop.in" \
            > "${XDG_CONFIG_HOME:-$HOME/.config}/autostart/tessera.desktop"
        echo "Tessera will start whenever you log in to the desktop."
    fi
fi

if [ "$was_running" -eq 1 ] || [ "$AUTOSTART" -eq 1 ]; then
    "$PREFIX/tessera" start
fi

echo
echo "Installed Tessera $(cat "$PREFIX/VERSION") to $PREFIX"
case ":$PATH:" in
    *":$BINDIR:"*) echo "Open it from your applications menu, or run: tessera" ;;
    *) echo "Open it from your applications menu, or run: $BINDIR/tessera"
       echo "(add $BINDIR to your PATH to type just 'tessera')" ;;
esac
echo "Your library lives in ${TESSERA_DATA:-${XDG_DATA_HOME:-$HOME/.local/share}/tessera}."
