# RK Studio — Linux Control App for Royal Kludge RK S98

Unofficial, native Rust desktop application (`eframe`/`egui`) for **Royal Kludge RK S98** keyboards on Linux.
Communicates directly via Linux `hidraw` (`ioctl`) with zero C HID library dependencies, using the wired 520-byte Feature Report `0x09` protocol.

> **Disclaimer:** This is an unofficial open-source community project not affiliated with Royal Kludge or Sino Wealth. Use at your own risk. The tool only sends standard runtime commands (lighting, per-key colors, clock/volume, and TFT display images) and never performs firmware flashing.
>
> **AI transparency:** This application was developed with the assistance of AI (Google Antigravity / Gemini) and verified directly against real `258a:01bf` hardware. All source code is open for review.
>
> **Language note:** The GUI is currently in **German** (an English UI toggle is on the roadmap).

## Features

- **Lighting & Effects:** All 18 built-in hardware lighting modes, brightness (`0–20` / `0%–100%`), speed (`1–5`), all 8 hardware palette colors, and custom RGB colors (including hex input) with readback verification.
- **Per-Key RGB & Saved Profiles:** Interactive keyboard painter (Command `0x06`, 378-byte planar RGB) with 1-click saved profiles (including **Blade Runner (1982)**, Gaming WASD, and Rainbow) that load directly onto the keyboard, plus saving and deleting custom profiles.
- **TFT Display (320 × 172):** Upload PNG, JPG, BMP, WebP, and animated GIFs (up to 60 frames) with drag & drop, Cover/Contain framing, zoom & pan, RGB565-accurate live preview, custom frame delay, and cancellable ACK-paced transfer (`0x0D`/`0x0C`).
- **Clock & Volume Sync:** Syncs local system date, time, weekday, and Linux desktop audio volume (`wpctl`/`pactl`) to the keyboard TFT screen (Command `0x0B`), manually or automatically (on startup, once daily, and on volume change).

## Compatibility

- **Verified hardware:** **RK S98-DE** (German ISO-QWERTZ, USB `258a:01bf`).
- **Other RK S98 revisions (old & new):** Devices are discovered dynamically by verifying the USB HID report descriptor (`VID 0x258A`, Feature Report `0x09` with a 519-byte payload). Other wired RK S98 revisions (such as `0174`, `01AF`, `0224`, etc.) should work as well — feedback and test reports are welcome.
- **Connection:** **Wired USB only** (2.4 GHz wireless dongle and Bluetooth are not supported).
- **Layout:** Visual key preview currently uses the **ISO layout** (DE/EN keycap legends toggleable).

## Build & Install

### Run directly (without installing)
```bash
cargo build --release
./target/release/rk-studio
```

### Install to application menu (`~/.local/bin` + desktop entry)
```bash
./install.sh
```
**RK Studio** will appear in your desktop application launcher with its icon.

## CLI Usage

```bash
rk-studio info
rk-studio modes
rk-studio sync-clock
rk-studio light 1 20 2 "#00B4FF"
rk-studio preset blade-runner 1 20
rk-studio upload ./image.gif
```

## Persistent Non-Root Access (`udev`)

To allow non-root access to `/dev/hidraw*` across reboots:

```bash
sudo cp 99-rk-s98.rules /etc/udev/rules.d/
sudo udevadm control --reload-rules && sudo udevadm trigger
```

## Uninstall

### Automatic script
```bash
./uninstall.sh
```
This cleanly removes:
- installed binary (`~/.local/bin/rk-studio`)
- desktop launcher & icon (`~/.local/share/applications/rk-studio.desktop`, `~/.local/share/icons/hicolor/scalable/apps/rk-studio.svg`)
- local app settings (`~/.config/rk-studio/`)
- optional user `systemd` units if present

### Manual uninstall
```bash
rm -f ~/.local/bin/rk-studio \
      ~/.local/share/applications/rk-studio.desktop \
      ~/.local/share/icons/hicolor/scalable/apps/rk-studio.svg
rm -rf ~/.config/rk-studio
# If the udev rule was installed:
sudo rm -f /etc/udev/rules.d/99-rk-s98.rules && sudo udevadm control --reload-rules
```
Afterward, you can simply delete the project folder.

## Roadmap / Next Steps

- [ ] Switchable **ISO / US-ANSI** keyboard layout in the visual preview
- [ ] **English / German (EN/DE)** UI language switch
- [ ] Community testing across additional RK S98 hardware/firmware revisions (e.g. `0174`, `01AF`, `0224`)

## License

MIT — see [LICENSE](LICENSE).
