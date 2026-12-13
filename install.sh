#!/usr/bin/env bash
set -euo pipefail

REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BIN_SRC="$REPO_DIR/target/release/rk-studio"
BIN_DIR="$HOME/.local/bin"
APP_DIR="$HOME/.local/share/applications"
ICON_DIR="$HOME/.local/share/icons/hicolor/scalable/apps"

if [[ ! -x "$BIN_SRC" ]]; then
    echo "Baue Release-Binary…"
    (cd "$REPO_DIR" && cargo build --release)
fi

mkdir -p "$BIN_DIR" "$APP_DIR" "$ICON_DIR"
install -m 755 "$BIN_SRC" "$BIN_DIR/rk-studio"
install -m 644 "$REPO_DIR/rk-studio.svg" "$ICON_DIR/rk-studio.svg"

cat > "$APP_DIR/rk-studio.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=RK Studio
Comment=Royal Kludge RK-S98RGB Steuerung (RGB, TFT-Display, Uhrzeit)
Exec=$BIN_DIR/rk-studio
Icon=$ICON_DIR/rk-studio.svg
Terminal=false
Categories=Utility;HardwareSettings;
Keywords=keyboard;rgb;royal kludge;rks98;tft;
EOF

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$APP_DIR" 2>/dev/null || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t "$HOME/.local/share/icons/hicolor" 2>/dev/null || true
fi

echo "RK Studio wurde installiert:"
echo "  Binary:   $BIN_DIR/rk-studio"
echo "  Starter:  $APP_DIR/rk-studio.desktop"
echo "  Icon:     $ICON_DIR/rk-studio.svg"
echo "Du findest 'RK Studio' jetzt direkt im Anwendungsmenü."
