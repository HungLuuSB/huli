#!/bin/sh
# Builds Huli and installs it for the current user.
set -eu
cd "$(dirname "$0")"
data="${XDG_DATA_HOME:-$HOME/.local/share}"

cargo build --release --locked
install -Dm755 target/release/huli "$HOME/.local/bin/huli"
install -Dm644 assets/huli.desktop "$data/applications/huli.desktop"
install -Dm644 assets/huli.svg "$data/icons/hicolor/scalable/apps/huli.svg"
if command -v update-desktop-database >/dev/null; then
    update-desktop-database -q "$data/applications" || true
fi
echo "Installed. Start Huli from the app launcher, or run: huli"
