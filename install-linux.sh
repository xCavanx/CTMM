#!/usr/bin/env bash
# Adds CTMM (Cavan Tushonka Mod Manager) to your app menu and puts an icon on your desktop.
# Run once:  ./install-linux.sh        Remove:  ./install-linux.sh --uninstall
set -e
HERE="$(cd "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")" && pwd)"
APPS="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
ICONS="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/256x256/apps"
DESKTOP_DIR="$(xdg-user-dir DESKTOP 2>/dev/null || echo "$HOME/Desktop")"
NAME="ctmm"
OLD_NAME="cavan-spt-mod-manager"   # menu entry made by versions up to 2.0

remove_entries() {
    for n in "$NAME" "$OLD_NAME"; do
        rm -f "$APPS/$n.desktop" "$DESKTOP_DIR/$n.desktop" "$ICONS/$n.png"
    done
}

if [ "$1" = "--uninstall" ]; then
    remove_entries
    command -v update-desktop-database >/dev/null && update-desktop-database "$APPS" >/dev/null 2>&1 || true
    echo "Removed menu entry and desktop icon."
    exit 0
fi

BIN=""
for c in "$HERE/CTMM" "$HERE/dist/CTMM" "$HERE/target/release/CTMM"; do
    if [ -f "$c" ]; then BIN="$c"; break; fi
done
if [ -z "$BIN" ]; then
    echo "CTMM not found next to this script. Download the Linux build, or run ./build-linux.sh first." >&2
    exit 1
fi
chmod +x "$BIN"

ICON=""
for c in "$HERE/icon.png" "$HERE/assets/icon.png"; do
    if [ -f "$c" ]; then ICON="$c"; break; fi
done
remove_entries
mkdir -p "$APPS" "$ICONS"
[ -n "$ICON" ] && cp "$ICON" "$ICONS/$NAME.png"

ENTRY="[Desktop Entry]
Type=Application
Version=1.0
Name=CTMM
GenericName=Cavan Tushonka Mod Manager
Comment=Install and manage Single Player Tarkov (SPT) mods
Exec=\"$BIN\" %F
Path=$(dirname "$BIN")
Icon=$NAME
Terminal=false
Categories=Game;Utility;
Keywords=SPT;Tarkov;mods;BepInEx;CTMM;Cavan;
MimeType=application/zip;application/x-7z-compressed;application/vnd.rar;application/x-rar;
StartupWMClass=ctmm
"

printf '%s' "$ENTRY" > "$APPS/$NAME.desktop"
chmod +x "$APPS/$NAME.desktop"

if [ -d "$DESKTOP_DIR" ]; then
    printf '%s' "$ENTRY" > "$DESKTOP_DIR/$NAME.desktop"
    chmod +x "$DESKTOP_DIR/$NAME.desktop"
    # GNOME needs launchers to be marked trusted; KDE just needs the exec bit
    command -v gio >/dev/null && gio set "$DESKTOP_DIR/$NAME.desktop" metadata::trusted true 2>/dev/null || true
fi
command -v update-desktop-database >/dev/null && update-desktop-database "$APPS" >/dev/null 2>&1 || true

echo "Installed! Look for \"CTMM\" in your app menu (Games) or double-click the desktop icon."
echo "Program: $BIN"
