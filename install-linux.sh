#!/usr/bin/env bash
# Adds CTMM (Cavan Tushonka Mod Manager) to your app menu and puts an icon on your desktop.
# Run once:  ./install-linux.sh        Remove:  ./install-linux.sh --uninstall
# (The program can do this itself too: CTMM --install, or Settings → Add CTMM to the app menu.)
set -e
HERE="$(cd "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")" && pwd)"
BIN=""
for c in "$HERE/CTMM" "$HERE/CTMM-linux-x86_64" "$HERE/dist/CTMM" "$HERE/target/release/CTMM"; do
    if [ -f "$c" ]; then BIN="$c"; break; fi
done
if [ -z "$BIN" ]; then
    echo "CTMM not found next to this script. Download it from the Releases page, or run ./build-linux.sh first." >&2
    exit 1
fi
chmod +x "$BIN"
if [ "$1" = "--uninstall" ]; then
    exec "$BIN" --uninstall
fi
exec "$BIN" --install
