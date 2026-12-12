# RK Studio — Linux-Steuerung für Royal Kludge RK-S98RGB ISO (`258a:01bf`)

Inoffizielle, native Rust-Desktop-Anwendung (`eframe`/`egui`) ohne C-HID-Bibliotheken (reines Linux `hidraw` via `ioctl`).
Ersetzt die Royal-Kludge-Windows-Software unter Linux für das verkabelte 520-Byte-Report-`0x09`-Protokoll.

> **Hinweis:** Dies ist ein inoffizielles Open-Source-Community-Projekt ohne Verbindung zu Royal Kludge oder Sino Wealth. Nutzung auf eigene Gefahr (das Tool sendet ausschließlich normale Beleuchtungs-, Display- und Uhrzeit-Befehle und führt keine Firmware-Flashes durch).

## Funktionen

- **Beleuchtung & Modi:** Alle 18 Hardware-Modi, Helligkeit `0–20` (`0%–100%`), Tempo `1–5`, alle 8 Hardware-Paletten, eigene RGB-Farben (inkl. Hex-Eingabe) sowie Profil-Wechsel (`Profil 1–3`) mit Readback-Verifikation.
- **Einzel-Tasten-Farben:** Interaktive RK-S98RGB-ISO-Tastaturansicht zum Bemalen einzelner Tasten (Command `0x06`, 378 Bytes planar RGB) inkl. **Blade Runner (1982)**-, Gaming- und Regenbogen-Vorlagen.
- **TFT-Display (320 × 172):** Lädt PNG, JPG, BMP, WebP und animierte GIFs (bis 60 Frames), inkl. Drag & Drop, Ausfüllen/Einpassen, Zoom & Pan, RGB565-Vorschau, Frame-Geschwindigkeit und abbrechbarem Fortschrittsbalken (`0x0D`/`0x0C` mit ACK-Steuerung).
- **Uhrzeit & Lautstärke:** Synchronisiert lokale Systemzeit (inkl. Datum & Wochentag) und aktuelle Linux-Lautstärke (`wpctl`/`pactl`) auf den Tastatur-Bildschirm (Command `0x0B`), manuell oder automatisch (beim Start, 1× täglich & bei Lautstärkeänderung).

## Bauen & Installieren

### Direkt starten (ohne Installation)
```bash
cargo build --release
./target/release/rk-studio
```

### Ins Anwendungsmenü installieren (`~/.local/bin` + Starter-Eintrag)
```bash
./install.sh
```
Danach erscheint **RK Studio** direkt im Anwendungsmenü / Startmenü.

## CLI-Befehle (z. B. für Autostart / Skripte)

```bash
rk-studio info
rk-studio modes
rk-studio sync-clock
rk-studio light 1 20 2 "#00B4FF"
rk-studio preset blade-runner 1 20
rk-studio upload ./bild.gif
```

## Dauerhafte Zugriffsrechte (udev)

Damit `/dev/hidraw*` auch nach einem Neustart ohne `sudo` beschreibbar bleibt:

```bash
sudo cp 99-rk-s98.rules /etc/udev/rules.d/
sudo udevadm control --reload-rules && sudo udevadm trigger
```

## Deinstallieren

### Automatisch per Skript
```bash
./uninstall.sh
```
Das Skript entfernt sauber:
- das installierte Binary (`~/.local/bin/rk-studio`)
- den Menü-Eintrag & das Icon (`~/.local/share/applications/rk-studio.desktop`, `~/.local/share/icons/hicolor/scalable/apps/rk-studio.svg`)
- gespeicherte App-Einstellungen (`~/.config/rk-studio/`)
- eventuell angelegte `systemd`-User-Dienste (`blade-runner-rgb.*` / `blade-runner-wake.service`)

### Manuell (falls gewünscht)
```bash
rm -f ~/.local/bin/rk-studio \
      ~/.local/share/applications/rk-studio.desktop \
      ~/.local/share/icons/hicolor/scalable/apps/rk-studio.svg
rm -rf ~/.config/rk-studio
# Falls udev-Regel installiert wurde:
sudo rm -f /etc/udev/rules.d/99-rk-s98.rules && sudo udevadm control --reload-rules
```
Anschließend kann einfach der Projektordner selbst gelöscht werden.
