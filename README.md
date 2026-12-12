# RK Studio — Linux-Steuerung für Royal Kludge RK-S98RGB ISO (`258a:01bf`)

Native Rust-Desktop-Anwendung (`eframe`/`egui`) ohne C-HID-Bibliotheken (reines Linux `hidraw` via `ioctl`).
Ersetzt die Royal-Kludge-Windows-Software unter Linux für das verkabelte 520-Byte-Report-`0x09`-Protokoll.

## Funktionen

- **Beleuchtung & Modi**: Alle 18 Hardware-Modi (Aus, Statisch, Atmend, Regenbogen, Verblassen, Regentropfen, Regenbogenrad, Welle/Ripple, Funkelnde Sterne, Leuchtspur, Schlange, Neon-Stream, Reaktiv, Sinuswelle, Seitenscan, Windmühle, Wasserfall, Blühend), Helligkeit `0–20` (`0%–100%`), Tempo `1–5`, alle 8 Hardware-Paletten, eigene RGB-Farben (inkl. Hex-Eingabe) sowie Profil-Wechsel (`Profil 1–3`) mit Readback-Verifikation.
- **Einzel-Tasten-Farben**: Interaktive RK-S98RGB-ISO-Tastaturansicht zum Bemalen einzelner Tasten (Command `0x06`, 378 Bytes planar RGB).
- **TFT-Display (320 × 172)**: Lädt PNG, JPG, BMP, WebP und animierte GIFs (bis 60 Frames), inkl. Drag & Drop, Ausfüllen/Einpassen, Zoom & Pan, RGB565-Vorschau, Frame-Geschwindigkeit und abbrechbarem Fortschrittsbalken (`0x0D`/`0x0C` mit ACK-Steuerung).
- **Uhrzeit & Lautstärke**: Synchronisiert lokale Systemzeit (inkl. Datum & Wochentag) und aktuelle Linux-Lautstärke (`wpctl`/`pactl`) auf den Tastatur-Bildschirm (Command `0x0B`), manuell oder automatisch im Hintergrund.

## Bauen & Starten

```bash
cargo build --release
./target/release/rk-studio
```

## CLI-Befehle (z. B. für Autostart / Skripte)

```bash
./target/release/rk-studio info
./target/release/rk-studio modes
./target/release/rk-studio sync-clock
./target/release/rk-studio light 1 20 2 "#00B4FF"
./target/release/rk-studio preset blade-runner 1 20
./target/release/rk-studio upload ./bild.gif
```

## Dauerhafte Zugriffsrechte (udev)

Damit `/dev/hidraw*` auch nach einem Neustart ohne `sudo` beschreibbar bleibt:

```bash
sudo cp 99-rk-s98.rules /etc/udev/rules.d/
sudo udevadm control --reload-rules && sudo udevadm trigger
```
