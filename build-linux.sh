#!/usr/bin/env bash
# Builds dist/CTMM (Linux). With --windows, also dist/CTMM.exe.
# Needs Rust (https://rustup.rs; on CachyOS/Arch: sudo pacman -S rustup && rustup default stable).
# For --windows: sudo pacman -S mingw-w64-gcc && rustup target add x86_64-pc-windows-gnu
set -e
cd "$(dirname "$(readlink -f "$0")")"
mkdir -p dist
cargo build --release
cp target/release/CTMM dist/
chmod +x dist/CTMM
echo "Built dist/CTMM"
if [ "$1" = "--windows" ]; then
    cargo build --release --target x86_64-pc-windows-gnu
    cp target/x86_64-pc-windows-gnu/release/CTMM.exe dist/
    echo "Built dist/CTMM.exe"
fi
echo "Double-click dist/CTMM, or run ./install-linux.sh to add a menu entry."
