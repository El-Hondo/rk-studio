# RK Studio

![Platform: Linux (Wayland / X11)](https://img.shields.io/badge/platform-Linux%20%28Wayland%20%2F%20X11%29-informational)
![Rust: Edition 2021](https://img.shields.io/badge/rust-2021-orange)
![License: MIT](https://img.shields.io/badge/license-MIT-green)
![AI-Assisted](https://img.shields.io/badge/built%20with-AI%20assistance-6f42c1)

A native, 100% pure-Rust Linux desktop application (`eframe`/`egui`) and CLI for **Royal Kludge RK S98** keyboards. It communicates directly with Linux `/dev/hidraw*` via `ioctl` (no C HID library dependencies) using the wired 520-byte Feature Report `0x09` protocol — replacing the Windows-only vendor software for RGB lighting, per-key profiles, clock/volume sync, and 320×172 TFT display uploads.

> **Language note:** The GUI is currently in **German** (an English UI switch is on the roadmap).

![RK Studio — Blade Runner (1982) Per-Key Profile](assets/screenshot.png)

---

## Features

- **18 Built-In Lighting Modes** — Full control over all hardware effects, brightness (`0–20` / `0%–100%`), animation speed (`1–5`), all 8 built-in hardware palette swatches, and custom RGB colors (with hex input) plus readback verification.
- **Per-Key RGB Painter & 1-Click Saved Profiles** — Paint individual keys on an interactive keyboard layout (Command `0x06`, 378-byte planar RGB). Save, delete, and load named profiles directly onto the keyboard with a single click (includes **Blade Runner (1982)**, Gaming WASD, and Rainbow presets).
- **320×172 TFT Display Image & GIF Upload** — Load PNG, JPG, BMP, WebP, and animated GIFs (up to 60 frames) via native file picker or drag & drop. Includes Cover/Contain framing, zoom & pan, RGB565-accurate live preview, custom frame delay, and a cancellable ACK-paced uploader (`0x0D`/`0x0C`).
- **Clock & System Volume Sync** — Synchronizes local date, time, weekday, and Linux desktop audio volume (`wpctl`/`pactl`) to the keyboard's TFT screen (Command `0x0B`), manually or automatically (on startup, once daily, and whenever volume changes).
- **Pure-Rust Linux `hidraw` Transport** — Dynamically inspects `/sys/class/hidraw` and parses the USB HID report descriptor before sending a single byte, with automatic retry and EP0 pacing.
- **Headless CLI Mode** — Every core feature (`info`, `modes`, `light`, `preset`, `sync-clock`, `upload`) can also be driven from scripts or `systemd` user services.

---

## Compatibility

| Aspect | Status |
| :--- | :--- |
| **Live-tested hardware** | **RK S98-DE** (German ISO-QWERTZ, USB `258a:01bf`) |
| **Other RK S98 revisions** | Auto-detected by HID report descriptor (`VID 0x258A`, Feature Report `0x09` / 519-byte payload) — other wired revisions (`0174`, `01AF`, `0224`, etc.) should work; community test reports welcome |
| **Connection** | **Wired USB only** (2.4 GHz wireless dongle and Bluetooth are not supported) |
| **Visual layout** | Currently **ISO layout** in the preview (DE/EN keycap legends toggleable) |

---

## Requirements

- **OS / Display Server:** Linux with Wayland or X11 (tested on Ubuntu GNOME / Wayland)
- **Rust toolchain:** `cargo` / `rustc` (Edition 2021)
- **System build libraries (Debian/Ubuntu):**
  ```bash
  sudo apt install libgtk-3-dev libgl1-mesa-dev libwayland-dev libx11-dev libfontconfig-dev
  ```
- **Optional (for volume sync):** PipeWire (`wpctl`) or PulseAudio (`pactl`)

---

## Quick Start

### 1. Build and run directly

```bash
git clone https://github.com/El-Hondo/rk-studio.git
cd rk-studio
cargo build --release
./target/release/rk-studio
```

### 2. Install to application menu (optional)

```bash
./install.sh
```

Installs `~/.local/bin/rk-studio`, the SVG icon, and `~/.local/share/applications/rk-studio.desktop` so **RK Studio** appears directly in your desktop launcher.

### 3. Persistent non-root USB access (`udev`, one-time)

To keep `/dev/hidraw*` writable without `sudo` across reboots:

```bash
sudo cp 99-rk-s98.rules /etc/udev/rules.d/
sudo udevadm control --reload-rules && sudo udevadm trigger
```

---

## CLI Usage

```bash
rk-studio info                           # Show detected keyboard, firmware info & active profiles
rk-studio modes                          # List all 18 lighting mode IDs
rk-studio sync-clock                     # Sync local time & desktop audio volume to TFT display
rk-studio light 1 20 2 "#00B4FF"         # Static mode, 100% brightness, custom RGB color
rk-studio preset blade-runner 1 20       # Load static Blade Runner (1982) per-key profile
rk-studio upload ./animation.gif         # Upload image or GIF to the 320x172 TFT display
```

---

## Uninstall

### Automatic script

```bash
./uninstall.sh
```

Cleanly removes `~/.local/bin/rk-studio`, the desktop entry & icon, local settings (`~/.config/rk-studio/`), and any optional user `systemd` units.

### Manual uninstall

```bash
rm -f ~/.local/bin/rk-studio \
      ~/.local/share/applications/rk-studio.desktop \
      ~/.local/share/icons/hicolor/scalable/apps/rk-studio.svg
rm -rf ~/.config/rk-studio
# If the udev rule was installed:
sudo rm -f /etc/udev/rules.d/99-rk-s98.rules && sudo udevadm control --reload-rules
```

Afterward, you can simply delete the repository directory.

---

## Project Structure

```text
rk-studio/
├── Cargo.toml / Cargo.lock   # Rust package manifest & locked dependencies
├── src/
│   ├── main.rs               # Entry point (native GUI by default + CLI subcommands)
│   ├── app.rs                # Native egui/eframe dark-mode UI & background USB worker
│   ├── hid.rs                # Pure-Rust Linux hidraw discovery, descriptor parser & ioctl I/O
│   ├── protocol.rs           # Verified 520-byte Report 0x09 wire protocol
│   ├── layout.rs             # Physical RK S98 ISO key coordinates & LED matrix indices
│   ├── presets.rs            # Built-in static per-key presets (Blade Runner 1982, Gaming, Rainbow)
│   ├── display.rs            # Image/GIF loader, Cover/Contain zoom & pan, big-endian RGB565 encoder
│   └── system.rs             # Linux volume reader (wpctl/pactl) & local JSON state persistence
├── 99-rk-s98.rules           # udev rule for non-root hidraw access
├── rk-studio.svg             # Application icon
├── rk-studio.desktop         # Generic XDG desktop entry
├── install.sh                # User-local installer (~/.local/bin + app menu)
├── uninstall.sh              # Clean uninstaller
└── LICENSE                   # MIT License
```

---

## Roadmap

- [ ] Switchable **ISO / US-ANSI** keyboard layout in the visual preview
- [ ] **English / German (EN/DE)** UI language switch
- [ ] Community testing across additional RK S98 hardware/firmware revisions (`0174`, `01AF`, `0224`, etc.)

---

## Transparency, Disclaimer & AI-Assisted Development

This project was created collaboratively with **AI coding assistance** (Google Antigravity / Gemini) — including protocol analysis, Rust implementation, native `egui` UI, debugging on Ubuntu Wayland, and documentation — directed, tested, and verified on real **RK S98-DE (`258a:01bf`)** hardware by the repository author.

This is an **unofficial community tool** and is not affiliated with or endorsed by Royal Kludge or Sino Wealth. It sends only standard runtime HID commands (lighting, per-key RGB, clock/volume, and TFT display images) and does not implement any firmware flashing or bootloader operations. As with any tool that communicates directly with `/dev/hidraw*`, review `src/hid.rs` and `src/protocol.rs` before running it on your system; use at your own risk.

## License

[MIT](LICENSE)
