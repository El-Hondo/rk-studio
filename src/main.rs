//! RK Studio — Native Linux control application (GUI + CLI) for Royal Kludge RK-S98RGB ISO (258a:01bf).

mod app;
mod display;
mod hid;
mod layout;
mod presets;
mod protocol;
mod system;

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use eframe::egui;

use crate::display::{encode_rgb565_be, render_frame_rgba, CropParams, FitMode, LoadedMedia};
use crate::hid::{discover, HidTransport};
use crate::protocol::{effect_info, KeyboardController, LightingState, EFFECTS};
use crate::system::{read_system_volume, SavedState};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();

    if args.is_empty() || args[0] == "gui" {
        if let Err(e) = run_gui() {
            eprintln!("GUI-Fehler: {e}");
            std::process::exit(1);
        }
        return;
    }

    if let Err(e) = run_cli(&args) {
        eprintln!("Fehler: {e}");
        std::process::exit(1);
    }
}

fn run_gui() -> Result<(), String> {
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("RK Studio — Royal Kludge RK-S98RGB")
            .with_inner_size([1040.0, 760.0])
            .with_min_inner_size([780.0, 580.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };

    eframe::run_native(
        "RK Studio",
        native_options,
        Box::new(|cc| Ok(Box::new(app::RkStudioApp::new(cc)))),
    )
    .map_err(|e| e.to_string())
}

fn run_cli(args: &[String]) -> Result<(), String> {
    match args[0].as_str() {
        "-h" | "--help" | "help" => {
            print_help();
            Ok(())
        }
        "info" => cmd_info(),
        "modes" => {
            for e in EFFECTS {
                println!(
                    "{:2}  {:<18} ({}){}",
                    e.id,
                    e.name_de,
                    e.name_en,
                    if e.fixed_color { " [feste Farben]" } else { "" }
                );
            }
            Ok(())
        }
        "sync-clock" => cmd_sync_clock(&args[1..]),
        "light" => cmd_light(&args[1..]),
        "preset" => cmd_preset(&args[1..]),
        "upload" => cmd_upload(&args[1..]),
        other => Err(format!("Unbekannter Befehl '{other}'. Siehe `rk-studio --help`.")),
    }
}

fn print_help() {
    println!(
        "RK Studio — Linux-Steuerung für Royal Kludge RK-S98RGB ISO (258a:01bf)\n\n\
         Verwendung:\n\
           rk-studio                                    Startet die grafische Oberfläche (Standard)\n\
           rk-studio info                               Zeigt erkannte Tastatur, Firmware & aktuelles Profil\n\
           rk-studio modes                              Listet alle 18 Lichtmodi auf\n\
           rk-studio sync-clock [lautstaerke 0-100]     Synchronisiert Uhrzeit & Lautstärke aufs TFT-Display\n\
           rk-studio light <mode-id> [bri 0-20] [spd 0-4] [pal 0-7 | #RRGGBB]\n\
                                                        Setzt Beleuchtungsmodus, Helligkeit, Tempo & Farbe\n\
           rk-studio preset <blade-runner|gaming|rainbow> [profil 1-3] [bri 4-20]\n\
                                                        Aktiviert ein statisches Einzel-Tasten-Profil\n\
           rk-studio upload <bild-oder-gif> [--contain] Überträgt ein Bild/GIF auf das 320x172 TFT-Display"
    );
}

fn cmd_preset(args: &[String]) -> Result<(), String> {
    let name = args
        .first()
        .map(String::as_str)
        .ok_or("Verwendung: rk-studio preset <blade-runner|gaming|rainbow> [profil 1-3] [bri 4-20]")?;

    let (label, map) = match name.to_ascii_lowercase().as_str() {
        "blade-runner" | "bladerunner" | "br1982" => {
            ("Blade Runner (1982 Classic)", presets::blade_runner_1982())
        }
        "gaming" | "wasd" => ("Gaming (WASD + Pfeile)", presets::gaming_wasd()),
        "rainbow" | "regenbogen" => ("Statischer Regenbogen", presets::static_rainbow()),
        _ => {
            return Err(format!(
                "Unbekannte Vorlage '{name}'. Verfügbar: blade-runner, gaming, rainbow"
            ));
        }
    };

    let board: u8 = args
        .get(1)
        .map(|s| s.parse::<u8>().map_err(|_| format!("Ungültiges Profil: {s}")))
        .transpose()?
        .unwrap_or(1)
        .clamp(1, 3)
        - 1;

    let brightness: u8 = args
        .get(2)
        .map(|s| s.parse::<u8>().map_err(|_| format!("Ungültige Helligkeit: {s}")))
        .transpose()?
        .unwrap_or(20)
        .clamp(4, 20);

    let transport = HidTransport::open_default()?;
    let ctrl = KeyboardController::new(transport);
    ctrl.apply_per_key(board, brightness, &map)?;

    let mut saved = SavedState::load();
    saved.per_key_rgb = map.to_vec();
    saved.save();

    println!(
        "Profil „{label}“ erfolgreich in Hardware-Profil {} aktiviert & gespeichert (Helligkeit {}/20).",
        board + 1,
        brightness
    );
    Ok(())
}

fn cmd_info() -> Result<(), String> {
    let devs = discover();
    if devs.is_empty() {
        return Err("Keine Royal Kludge Tastatur (VID 258A) gefunden.".into());
    }
    for d in &devs {
        println!(
            "{}  {:04X}:{:04X}  {}  [{}]",
            d.dev_path.display(),
            d.vid,
            d.pid,
            d.model_label,
            d.detail
        );
    }
    let transport = HidTransport::open_default()?;
    let ctrl = KeyboardController::new(transport);
    if let Ok(fw) = ctrl.read_info() {
        println!("Signatur (Psd): {}  |  Firmware-Code: {}", fw.psd_hex(), fw.version_hex);
    }
    let saved = SavedState::load();
    for board in 0..3u8 {
        let cached = saved.color_table_for(board);
        let (st, _, _) = ctrl.read_lighting(board, Some(&cached))?;
        let eff = effect_info(st.effect).map(|e| e.name_de).unwrap_or("?");
        println!(
            "Profil {}: {} (Effekt={}, Helligkeit={}/20, Tempo={}/4, Palette={}, Einzel-Tasten={})",
            board + 1,
            eff,
            st.effect,
            st.brightness,
            st.speed,
            st.palette_index,
            st.per_key_mode
        );
    }
    Ok(())
}

fn cmd_sync_clock(args: &[String]) -> Result<(), String> {
    let vol: u8 = if let Some(v) = args.first() {
        v.parse::<u8>()
            .map_err(|_| format!("Ungültige Lautstärke: {v}"))?
            .min(100)
    } else {
        read_system_volume().unwrap_or(50)
    };
    let transport = HidTransport::open_default()?;
    let ctrl = KeyboardController::new(transport);
    let now = ctrl.sync_clock_and_volume(vol)?;
    println!(
        "Uhr & Lautstärke synchronisiert: {} (Lautstärke {}%)",
        now.format("%d.%m.%Y %H:%M:%S"),
        vol
    );
    Ok(())
}

fn cmd_light(args: &[String]) -> Result<(), String> {
    if args.is_empty() {
        return Err("Verwendung: rk-studio light <mode-id 0-17> [bri 0-20] [spd 0-4] [pal 0-7 | #RRGGBB]".into());
    }
    let effect: u8 = args[0]
        .parse()
        .map_err(|_| format!("Ungültige Modus-ID: {}", args[0]))?;
    let eff = effect_info(effect).ok_or_else(|| format!("Unbekannte Modus-ID {effect} (0..17)"))?;
    let brightness: u8 = args
        .get(1)
        .map(|s| s.parse::<u8>().map_err(|_| format!("Ungültige Helligkeit: {s}")))
        .transpose()?
        .unwrap_or(20)
        .min(20);
    let speed: u8 = args
        .get(2)
        .map(|s| s.parse::<u8>().map_err(|_| format!("Ungültige Geschwindigkeit: {s}")))
        .transpose()?
        .unwrap_or(2)
        .min(4);

    let mut palette_index = 7u8;
    let mut use_custom_rgb = false;
    let mut custom_rgb = [255u8, 255, 255];

    if let Some(color_arg) = args.get(3) {
        if let Some(hex) = color_arg.strip_prefix('#') {
            if hex.len() != 6 {
                return Err("Hex-Farbe muss #RRGGBB sein.".into());
            }
            custom_rgb = [
                u8::from_str_radix(&hex[0..2], 16).map_err(|_| "Ungültige Hex-Farbe")?,
                u8::from_str_radix(&hex[2..4], 16).map_err(|_| "Ungültige Hex-Farbe")?,
                u8::from_str_radix(&hex[4..6], 16).map_err(|_| "Ungültige Hex-Farbe")?,
            ];
            use_custom_rgb = true;
            palette_index = 0;
        } else {
            palette_index = color_arg
                .parse::<u8>()
                .map_err(|_| format!("Ungültiger Paletten-Index: {color_arg}"))?
                .min(7);
        }
    }

    let desired = LightingState {
        effect,
        brightness,
        speed,
        palette_index,
        custom_rgb,
        use_custom_rgb,
        per_key_mode: false,
    };

    let mut saved = SavedState::load();
    let cached = saved.color_table_for(0);
    let transport = HidTransport::open_default()?;
    let ctrl = KeyboardController::new(transport);
    let (_prof, new_colors) = ctrl.apply_lighting(0, &desired, &cached)?;
    saved.set_color_table_for(0, &new_colors);
    saved.save();

    println!(
        "Gespeichert & verifiziert: {} (Helligkeit {}/20, Tempo {}/4)",
        eff.name_de, brightness, speed
    );
    Ok(())
}

fn cmd_upload(args: &[String]) -> Result<(), String> {
    if args.is_empty() {
        return Err("Verwendung: rk-studio upload <pfad-zu-bild-oder-gif> [--contain]".into());
    }
    let path = PathBuf::from(&args[0]);
    let fit = if args.iter().any(|a| a == "--contain") {
        FitMode::Contain
    } else {
        FitMode::Cover
    };
    let media = LoadedMedia::load_from_path(&path)?;
    let crop = CropParams {
        fit,
        ..Default::default()
    };
    let frames: Vec<Vec<u8>> = media
        .source_frames
        .iter()
        .map(|src| encode_rgb565_be(&render_frame_rgba(src, crop)))
        .collect();

    let transport = HidTransport::open_default()?;
    let mut ctrl = KeyboardController::new(transport);
    let cancel = AtomicBool::new(false);
    println!(
        "Übertrage {} ({} Frame(s)) aufs TFT-Display…",
        media.path_label,
        frames.len()
    );
    let count = ctrl.upload_display(&frames, media.delay_ms, &cancel, |p| {
        if p.chunk % 25 == 0 || p.chunk == p.total_chunks {
            println!(
                "  Frame {}/{} · Paket {}/{} ({:.0}%)",
                p.frame,
                p.total_frames,
                p.chunk,
                p.total_chunks,
                (p.chunk as f32 / p.total_chunks as f32) * 100.0
            );
        }
    })?;
    println!("Fertig: {count} Frame(s) übertragen.");
    Ok(())
}
