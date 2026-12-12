#!/usr/bin/env bash
set -euo pipefail

echo "Deinstalliere RK Studio…"

# 1. Binary, Anwendungsmenü-Starter & Icon entfernen
rm -f "$HOME/.local/bin/rk-studio"
rm -f "$HOME/.local/share/applications/rk-studio.desktop"
rm -f "$HOME/.local/share/icons/hicolor/scalable/apps/rk-studio.svg"

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$HOME/.local/share/applications" 2>/dev/null || true
fi

# 2. Lokale Einstellungen / gespeicherte Farbtabellen entfernen
if [[ -d "$HOME/.config/rk-studio" ]]; then
    rm -rf "$HOME/.config/rk-studio"
    echo "  Entfernt: $HOME/.config/rk-studio"
fi

# 3. Optionale systemd-User-Dienste stoppen & entfernen (falls vorhanden)
SYSTEMD_USER_DIR="$HOME/.config/systemd/user"
UNITS=(
    "blade-runner-rgb.service"
    "blade-runner-wake.service"
    "blade-runner-rgb-daily.timer"
)
FOUND_UNIT=0
for unit in "${UNITS[@]}"; do
    if [[ -f "$SYSTEMD_USER_DIR/$unit" ]]; then
        systemctl --user disable --now "$unit" 2>/dev/null || true
        rm -f "$SYSTEMD_USER_DIR/$unit"
        echo "  Entfernt: $SYSTEMD_USER_DIR/$unit"
        FOUND_UNIT=1
    fi
done
if [[ "$FOUND_UNIT" -eq 1 ]]; then
    systemctl --user daemon-reload 2>/dev/null || true
fi

echo "RK Studio wurde aus dem Benutzerprofil entfernt."

# 4. Hinweis zur optionalen systemweiten udev-Regel
if [[ -f "/etc/udev/rules.d/99-rk-s98.rules" ]]; then
    echo ""
    echo "Hinweis: Die systemweite udev-Regel erfordert Root-Rechte zum Entfernen:"
    echo "  sudo rm -f /etc/udev/rules.d/99-rk-s98.rules && sudo udevadm control --reload-rules"
fi
