//! Native Linux desktop GUI for RK-S98RGB ISO (`258a:01bf`) built with `eframe`/`egui`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant};

use chrono::{Datelike, Local};
use eframe::egui::{self, Color32, ColorImage, CornerRadius, Pos2, Rect, RichText, Sense, Stroke, TextureHandle, TextureOptions, Vec2};

use crate::display::{
    encode_rgb565_be, generate_sample_banner, quantize_preview_rgba, render_frame_rgba, CropParams,
    FitMode, LoadedMedia,
};
use crate::hid::{self, DeviceInfo, HidTransport};
use crate::layout::{BOARD_HEIGHT, BOARD_WIDTH, KEYS, KNOB_CENTER, TFT_RECT};
use crate::protocol::{
    effect_info, FirmwareInfo, KeyboardController, LightingState, UploadProgress, COLORS_LEN,
    DISPLAY_CHUNKS_PER_FRAME, DISPLAY_HEIGHT, DISPLAY_MAX_FRAMES, DISPLAY_WIDTH, EFFECTS,
    PALETTE_SWATCHES, PER_KEY_SLOTS,
};
use crate::system::{read_system_volume, SavedState};

// ── Background Worker Protocol ────────────────────────────────────────────────

enum WorkerCmd {
    ConnectAndRead {
        board: u8,
        cached_colors: [u8; COLORS_LEN],
    },
    ReadProfile {
        board: u8,
        cached_colors: [u8; COLORS_LEN],
    },
    ApplyLighting {
        board: u8,
        lighting: LightingState,
        cached_colors: [u8; COLORS_LEN],
    },
    ApplyPerKey {
        board: u8,
        brightness: u8,
        per_key_rgb: [[u8; 3]; PER_KEY_SLOTS],
    },
    SyncClock {
        volume: u8,
    },
    UploadDisplay {
        frames: Vec<Vec<u8>>,
        delay_ms: u16,
        cancel: Arc<AtomicBool>,
    },
}

enum WorkerEvent {
    Connected {
        device: DeviceInfo,
        all_devices: Vec<DeviceInfo>,
        firmware: Option<FirmwareInfo>,
        board: u8,
        lighting: LightingState,
        hw_colors: Option<[u8; COLORS_LEN]>,
    },
    Disconnected {
        all_devices: Vec<DeviceInfo>,
        reason: String,
    },
    ProfileLoaded {
        board: u8,
        lighting: LightingState,
        hw_colors: Option<[u8; COLORS_LEN]>,
    },
    LightingApplied {
        board: u8,
        lighting: LightingState,
        updated_colors: [u8; COLORS_LEN],
    },
    PerKeyApplied {
        board: u8,
    },
    ClockSynced {
        time_text: String,
        volume: u8,
    },
    UploadProgress(UploadProgress),
    UploadDone {
        frames: usize,
    },
    Error(String),
}

fn spawn_worker(ctx: egui::Context) -> (mpsc::Sender<WorkerCmd>, mpsc::Receiver<WorkerEvent>) {
    let (cmd_tx, cmd_rx) = mpsc::channel::<WorkerCmd>();
    let (evt_tx, evt_rx) = mpsc::channel::<WorkerEvent>();

    thread::spawn(move || {
        let mut controller: Option<KeyboardController> = None;

        while let Ok(cmd) = cmd_rx.recv() {
            match cmd {
                WorkerCmd::ConnectAndRead {
                    board,
                    cached_colors,
                } => {
                    controller = None;
                    let all_devices = hid::discover();
                    match hid::find_supported().and_then(|d| HidTransport::open(&d)) {
                        Ok(transport) => {
                            let info = transport.info.clone();
                            let ctrl = KeyboardController::new(transport);
                            let firmware = ctrl.read_info().ok();
                            match ctrl.read_lighting(board, Some(&cached_colors)) {
                                Ok((lighting, _profile, hw_colors)) => {
                                    controller = Some(ctrl);
                                    let _ = evt_tx.send(WorkerEvent::Connected {
                                        device: info,
                                        all_devices,
                                        firmware,
                                        board,
                                        lighting,
                                        hw_colors,
                                    });
                                }
                                Err(e) => {
                                    let _ = evt_tx.send(WorkerEvent::Disconnected {
                                        all_devices,
                                        reason: format!("Profil konnte nicht gelesen werden: {e}"),
                                    });
                                }
                            }
                        }
                        Err(reason) => {
                            let _ = evt_tx.send(WorkerEvent::Disconnected {
                                all_devices,
                                reason,
                            });
                        }
                    }
                }

                WorkerCmd::ReadProfile {
                    board,
                    cached_colors,
                } => {
                    if let Some(ctrl) = controller.as_ref() {
                        match ctrl.read_lighting(board, Some(&cached_colors)) {
                            Ok((lighting, _profile, hw_colors)) => {
                                let _ = evt_tx.send(WorkerEvent::ProfileLoaded {
                                    board,
                                    lighting,
                                    hw_colors,
                                });
                            }
                            Err(e) => {
                                let _ = evt_tx.send(WorkerEvent::Error(e));
                            }
                        }
                    } else {
                        let _ = evt_tx.send(WorkerEvent::Error("Keine Tastatur verbunden.".into()));
                    }
                }

                WorkerCmd::ApplyLighting {
                    board,
                    lighting,
                    cached_colors,
                } => {
                    if let Some(ctrl) = controller.as_ref() {
                        match ctrl.apply_lighting(board, &lighting, &cached_colors) {
                            Ok((_profile, updated_colors)) => {
                                let _ = evt_tx.send(WorkerEvent::LightingApplied {
                                    board,
                                    lighting,
                                    updated_colors,
                                });
                            }
                            Err(e) => {
                                let _ = evt_tx.send(WorkerEvent::Error(e));
                            }
                        }
                    } else {
                        let _ = evt_tx.send(WorkerEvent::Error("Keine Tastatur verbunden.".into()));
                    }
                }

                WorkerCmd::ApplyPerKey {
                    board,
                    brightness,
                    per_key_rgb,
                } => {
                    if let Some(ctrl) = controller.as_ref() {
                        match ctrl.apply_per_key(board, brightness, &per_key_rgb) {
                            Ok(_) => {
                                let _ = evt_tx.send(WorkerEvent::PerKeyApplied { board });
                            }
                            Err(e) => {
                                let _ = evt_tx.send(WorkerEvent::Error(e));
                            }
                        }
                    } else {
                        let _ = evt_tx.send(WorkerEvent::Error("Keine Tastatur verbunden.".into()));
                    }
                }

                WorkerCmd::SyncClock { volume } => {
                    if let Some(ctrl) = controller.as_ref() {
                        match ctrl.sync_clock_and_volume(volume) {
                            Ok(now) => {
                                let _ = evt_tx.send(WorkerEvent::ClockSynced {
                                    time_text: now.format("%d.%m.%Y %H:%M:%S").to_string(),
                                    volume,
                                });
                            }
                            Err(e) => {
                                let _ = evt_tx.send(WorkerEvent::Error(e));
                            }
                        }
                    } else {
                        let _ = evt_tx.send(WorkerEvent::Error("Keine Tastatur verbunden.".into()));
                    }
                }

                WorkerCmd::UploadDisplay {
                    frames,
                    delay_ms,
                    cancel,
                } => {
                    if let Some(ctrl) = controller.as_mut() {
                        let tx_prog = evt_tx.clone();
                        let ctx_prog = ctx.clone();
                        match ctrl.upload_display(&frames, delay_ms, &cancel, |p| {
                            let _ = tx_prog.send(WorkerEvent::UploadProgress(p));
                            ctx_prog.request_repaint();
                        }) {
                            Ok(count) => {
                                let _ = evt_tx.send(WorkerEvent::UploadDone { frames: count });
                            }
                            Err(e) => {
                                let _ = evt_tx.send(WorkerEvent::Error(e));
                            }
                        }
                    } else {
                        let _ = evt_tx.send(WorkerEvent::Error("Keine Tastatur verbunden.".into()));
                    }
                }
            }
            ctx.request_repaint();
        }
    });

    (cmd_tx, evt_rx)
}

// ── UI State ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Lighting,
    PerKey,
    Display,
    ClockDevice,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StatusKind {
    Info,
    Ok,
    Err,
}

pub struct RkStudioApp {
    tab: Tab,
    cmd_tx: mpsc::Sender<WorkerCmd>,
    evt_rx: mpsc::Receiver<WorkerEvent>,

    saved: SavedState,
    connected_device: Option<DeviceInfo>,
    all_devices: Vec<DeviceInfo>,
    firmware: Option<FirmwareInfo>,
    active_board: u8, // 0..=2

    lighting: LightingState,
    hex_input: String,
    busy: bool,

    // Per-key painter state
    per_key_rgb: [[u8; 3]; PER_KEY_SLOTS],
    brush_rgb: [u8; 3],
    eraser_mode: bool,

    // TFT display state
    media: Option<LoadedMedia>,
    crop: CropParams,
    last_rendered_crop: Option<(CropParams, usize)>,
    preview_textures: Vec<TextureHandle>,
    preview_frame_idx: usize,
    preview_playing: bool,
    preview_last_tick: Instant,
    gif_delay_ms: u16,
    upload_cancel: Option<Arc<AtomicBool>>,
    upload_progress: Option<UploadProgress>,

    // Clock & volume sync
    last_clock_sync: Option<Instant>,
    last_clock_sync_label: String,
    last_volume: u8,
    last_volume_poll: Instant,

    // Per-key profile library UI
    new_profile_name: String,
    active_profile_name: Option<String>,

    // Status toast
    status_text: String,
    status_kind: StatusKind,
    started_at: Instant,
}

impl RkStudioApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        apply_dark_theme(&cc.egui_ctx);

        let saved = SavedState::load();
        let per_key_rgb = saved.per_key_array();
        let (cmd_tx, evt_rx) = spawn_worker(cc.egui_ctx.clone());

        let initial_vol = read_system_volume().unwrap_or(50);

        let app = Self {
            tab: Tab::Lighting,
            cmd_tx,
            evt_rx,
            saved,
            connected_device: None,
            all_devices: Vec::new(),
            firmware: None,
            active_board: 0,
            lighting: LightingState::default(),
            hex_input: "#00B4FF".into(),
            busy: true,
            per_key_rgb,
            brush_rgb: [0, 180, 255],
            eraser_mode: false,
            new_profile_name: String::new(),
            active_profile_name: None,
            media: None,
            crop: CropParams::default(),
            last_rendered_crop: None,
            preview_textures: Vec::new(),
            preview_frame_idx: 0,
            preview_playing: true,
            preview_last_tick: Instant::now(),
            gif_delay_ms: 100,
            upload_cancel: None,
            upload_progress: None,
            last_clock_sync: None,
            last_clock_sync_label: "Noch nicht synchronisiert".into(),
            last_volume: initial_vol,
            last_volume_poll: Instant::now(),
            status_text: "Suche nach Royal Kludge Tastatur…".into(),
            status_kind: StatusKind::Info,
            started_at: Instant::now(),
        };

        let cached = app.saved.color_table_for(0);
        let _ = app.cmd_tx.send(WorkerCmd::ConnectAndRead {
            board: 0,
            cached_colors: cached,
        });

        app
    }

    fn set_status(&mut self, kind: StatusKind, text: impl Into<String>) {
        self.status_kind = kind;
        self.status_text = text.into();
    }

    fn send_reconnect(&mut self) {
        self.busy = true;
        self.set_status(StatusKind::Info, "Verbinde mit Tastatur…");
        let cached = self.saved.color_table_for(self.active_board);
        let _ = self.cmd_tx.send(WorkerCmd::ConnectAndRead {
            board: self.active_board,
            cached_colors: cached,
        });
    }

    fn send_apply_lighting(&mut self) {
        if self.connected_device.is_none() || self.upload_cancel.is_some() {
            return;
        }
        self.busy = true;
        self.lighting.per_key_mode = false;
        self.set_status(StatusKind::Info, "Schreibe Beleuchtung auf Tastatur…");
        let cached = self.saved.color_table_for(self.active_board);
        let _ = self.cmd_tx.send(WorkerCmd::ApplyLighting {
            board: self.active_board,
            lighting: self.lighting,
            cached_colors: cached,
        });
    }

    fn send_apply_per_key(&mut self) {
        if self.connected_device.is_none() || self.upload_cancel.is_some() {
            return;
        }
        self.busy = true;
        self.saved.per_key_rgb = self.per_key_rgb.to_vec();
        self.saved.save();
        self.set_status(StatusKind::Info, "Übertrage Einzel-Tasten-Farben…");
        let _ = self.cmd_tx.send(WorkerCmd::ApplyPerKey {
            board: self.active_board,
            brightness: self.lighting.brightness.max(4),
            per_key_rgb: self.per_key_rgb,
        });
    }

    fn send_sync_clock(&mut self) {
        if self.connected_device.is_none() || self.upload_cancel.is_some() {
            return;
        }
        let vol = if self.saved.sync_volume_with_clock {
            let v = read_system_volume().unwrap_or(self.last_volume);
            self.last_volume = v;
            v
        } else {
            0
        };
        let _ = self.cmd_tx.send(WorkerCmd::SyncClock { volume: vol });
    }

    fn load_media_path(&mut self, path: PathBuf) {
        match LoadedMedia::load_from_path(&path) {
            Ok(media) => {
                let msg = if media.original_frame_count > media.source_frames.len() {
                    format!(
                        "{} geladen ({} → {} Frames wegen 60-Frame-Limit)",
                        media.path_label,
                        media.original_frame_count,
                        media.source_frames.len()
                    )
                } else {
                    format!(
                        "{} geladen ({} Frame{})",
                        media.path_label,
                        media.source_frames.len(),
                        if media.source_frames.len() == 1 { "" } else { "s" }
                    )
                };
                self.gif_delay_ms = if media.delay_ms > 0 { media.delay_ms } else { 100 };
                self.media = Some(media);
                self.crop = CropParams::default();
                self.last_rendered_crop = None;
                self.preview_frame_idx = 0;
                self.preview_playing = true;
                self.set_status(StatusKind::Ok, msg);
            }
            Err(e) => {
                self.set_status(StatusKind::Err, e);
            }
        }
    }

    fn start_display_upload(&mut self) {
        if self.connected_device.is_none() || self.upload_cancel.is_some() {
            return;
        }
        let Some(media) = self.media.as_ref() else {
            return;
        };

        let frames: Vec<Vec<u8>> = media
            .source_frames
            .iter()
            .map(|src| {
                let rgba = render_frame_rgba(src, self.crop);
                encode_rgb565_be(&rgba)
            })
            .collect();

        let delay = if frames.len() > 1 { self.gif_delay_ms } else { 0 };
        let cancel = Arc::new(AtomicBool::new(false));
        self.upload_cancel = Some(cancel.clone());
        self.upload_progress = Some(UploadProgress {
            frame: 1,
            total_frames: frames.len(),
            chunk: 0,
            total_chunks: frames.len() * DISPLAY_CHUNKS_PER_FRAME,
        });
        self.set_status(
            StatusKind::Info,
            format!("Übertrage {} Frame(s) aufs TFT-Display…", frames.len()),
        );
        let _ = self.cmd_tx.send(WorkerCmd::UploadDisplay {
            frames,
            delay_ms: delay,
            cancel,
        });
    }

    fn rebuild_preview_textures(&mut self, ctx: &egui::Context) {
        let Some(media) = self.media.as_ref() else {
            self.preview_textures.clear();
            self.last_rendered_crop = None;
            return;
        };
        let key = (self.crop, media.source_frames.len());
        if self.last_rendered_crop == Some(key) && !self.preview_textures.is_empty() {
            return;
        }
        self.preview_textures.clear();
        for (idx, src) in media.source_frames.iter().enumerate() {
            let rgba = render_frame_rgba(src, self.crop);
            let quantized = quantize_preview_rgba(&rgba);
            let ci = ColorImage::from_rgba_unmultiplied([DISPLAY_WIDTH, DISPLAY_HEIGHT], &quantized);
            let tex = ctx.load_texture(
                format!("tft_preview_{idx}"),
                ci,
                TextureOptions::NEAREST,
            );
            self.preview_textures.push(tex);
        }
        self.preview_frame_idx = self.preview_frame_idx.min(self.preview_textures.len().saturating_sub(1));
        self.last_rendered_crop = Some(key);
    }

    fn poll_events(&mut self) {
        while let Ok(evt) = self.evt_rx.try_recv() {
            match evt {
                WorkerEvent::Connected {
                    device,
                    all_devices,
                    firmware,
                    board,
                    lighting,
                    hw_colors,
                } => {
                    self.busy = false;
                    self.all_devices = all_devices;
                    self.firmware = firmware;
                    self.active_board = board;
                    self.lighting = lighting;
                    self.hex_input = format!(
                        "#{:02X}{:02X}{:02X}",
                        lighting.custom_rgb[0], lighting.custom_rgb[1], lighting.custom_rgb[2]
                    );
                    if let Some(tbl) = hw_colors {
                        self.saved.set_color_table_for(board, &tbl);
                        self.saved.save();
                    }
                    let title = device.display_title();
                    self.connected_device = Some(device);
                    self.set_status(StatusKind::Ok, format!("Verbunden mit {title}"));

                    // Auto-sync clock on connect if enabled
                    if self.saved.auto_sync_clock {
                        self.send_sync_clock();
                    }
                }
                WorkerEvent::Disconnected {
                    all_devices,
                    reason,
                } => {
                    self.busy = false;
                    self.connected_device = None;
                    self.all_devices = all_devices;
                    self.firmware = None;
                    self.set_status(StatusKind::Err, reason);
                }
                WorkerEvent::ProfileLoaded {
                    board,
                    lighting,
                    hw_colors,
                } => {
                    self.busy = false;
                    self.active_board = board;
                    self.lighting = lighting;
                    self.hex_input = format!(
                        "#{:02X}{:02X}{:02X}",
                        lighting.custom_rgb[0], lighting.custom_rgb[1], lighting.custom_rgb[2]
                    );
                    if let Some(tbl) = hw_colors {
                        self.saved.set_color_table_for(board, &tbl);
                        self.saved.save();
                    }
                    self.set_status(
                        StatusKind::Ok,
                        format!("Profil {} von Tastatur geladen.", board + 1),
                    );
                }
                WorkerEvent::LightingApplied {
                    board,
                    lighting,
                    updated_colors,
                } => {
                    self.busy = false;
                    self.lighting = lighting;
                    self.saved.set_color_table_for(board, &updated_colors);
                    self.saved.save();
                    let name = effect_info(lighting.effect)
                        .map(|e| e.name_de)
                        .unwrap_or("Effekt");
                    self.set_status(
                        StatusKind::Ok,
                        format!(
                            "Beleuchtung gespeichert: {} · Helligkeit {}% (verifiziert)",
                            name,
                            lighting.brightness as u32 * 5
                        ),
                    );
                }
                WorkerEvent::PerKeyApplied { board } => {
                    self.busy = false;
                    self.lighting.per_key_mode = true;
                    self.set_status(
                        StatusKind::Ok,
                        format!("Einzel-Tasten-Beleuchtung in Profil {} aktiviert.", board + 1),
                    );
                }
                WorkerEvent::ClockSynced { time_text, volume } => {
                    self.last_clock_sync = Some(Instant::now());
                    self.last_clock_sync_label = format!("{time_text} (Lautstärke {volume}%)");
                    self.set_status(
                        StatusKind::Ok,
                        format!("Uhr & Lautstärke synchronisiert: {time_text} · {volume}%"),
                    );
                }
                WorkerEvent::UploadProgress(p) => {
                    self.upload_progress = Some(p);
                }
                WorkerEvent::UploadDone { frames } => {
                    self.upload_cancel = None;
                    self.upload_progress = None;
                    self.set_status(
                        StatusKind::Ok,
                        format!("Display-Upload erfolgreich ({frames} Frame{}).", if frames == 1 { "" } else { "s" }),
                    );
                }
                WorkerEvent::Error(e) => {
                    self.busy = false;
                    self.upload_cancel = None;
                    self.upload_progress = None;
                    self.set_status(StatusKind::Err, e);
                }
            }
        }
    }

    fn tick_background_sync(&mut self) {
        if self.connected_device.is_none() || self.upload_cancel.is_some() || !self.saved.auto_sync_clock {
            return;
        }
        // Poll desktop volume every 2s and sync immediately if volume changed
        if self.saved.sync_volume_with_clock && self.last_volume_poll.elapsed() >= Duration::from_secs(2) {
            self.last_volume_poll = Instant::now();
            if let Some(vol) = read_system_volume() {
                if vol != self.last_volume {
                    self.last_volume = vol;
                    self.send_sync_clock();
                    return;
                }
            }
        }
        // Periodic clock sync once per day (24h); startup & volume changes also trigger a sync
        let due = self
            .last_clock_sync
            .map(|t| t.elapsed() >= Duration::from_secs(24 * 60 * 60))
            .unwrap_or(false);
        if due {
            self.send_sync_clock();
        }
    }

    // ── Keyboard Preview Renderer ─────────────────────────────────────────────

    fn key_preview_color(&self, key_x: f32, key_y: f32, led_idx: usize, t: f32, per_key_editor: bool) -> Color32 {
        if per_key_editor || self.lighting.per_key_mode {
            let [r, g, b] = self.per_key_rgb[led_idx.min(PER_KEY_SLOTS - 1)];
            let scale = (self.lighting.brightness.max(4) as f32 / 20.0).clamp(0.15, 1.0);
            return Color32::from_rgb(
                (r as f32 * scale) as u8,
                (g as f32 * scale) as u8,
                (b as f32 * scale) as u8,
            );
        }

        if self.lighting.effect == 0 || self.lighting.brightness == 0 {
            return Color32::from_rgb(38, 41, 50);
        }

        let bri = (self.lighting.brightness as f32 / 20.0).clamp(0.12, 1.0);
        let speed_mul = 0.5 + self.lighting.speed as f32 * 0.45;
        let nx = (key_x / BOARD_WIDTH).clamp(0.0, 1.0);
        let ny = (key_y / BOARD_HEIGHT).clamp(0.0, 1.0);

        let base_rgb = if self.lighting.use_custom_rgb {
            self.lighting.custom_rgb
        } else if self.lighting.palette_index < 7 {
            PALETTE_SWATCHES[self.lighting.palette_index as usize].rgb
        } else {
            hsv_to_rgb((nx * 360.0 + t * 70.0 * speed_mul) % 360.0, 0.92, 1.0)
        };

        let is_rainbow = self.lighting.palette_index == 7 && !self.lighting.use_custom_rgb;

        let [r, g, b] = match self.lighting.effect {
            1 => base_rgb, // Static
            2 => {
                // Breathing
                let pulse = 0.25 + 0.75 * (0.5 + 0.5 * (t * 2.2 * speed_mul).sin());
                scale_rgb(base_rgb, pulse)
            }
            3 | 11 | 13 => {
                // Rainbow / Neon Stream / Sine Wave
                let hue = (nx * 320.0 - t * 110.0 * speed_mul).rem_euclid(360.0);
                if self.lighting.effect == 3 || is_rainbow {
                    hsv_to_rgb(hue, 0.92, 1.0)
                } else {
                    let wave = 0.35 + 0.65 * (0.5 + 0.5 * (nx * 10.0 - t * 3.5 * speed_mul).sin());
                    scale_rgb(base_rgb, wave)
                }
            }
            6 | 15 => {
                // Rainbow Wheel / Windmill
                let dx = nx - 0.5;
                let dy = ny - 0.5;
                let angle = dy.atan2(dx).to_degrees();
                let hue = (angle + t * 130.0 * speed_mul).rem_euclid(360.0);
                hsv_to_rgb(hue, 0.92, 1.0)
            }
            7 | 17 => {
                // Ripple / Blossoming
                let dist = ((nx - 0.5).powi(2) + (ny - 0.5).powi(2)).sqrt();
                let wave = 0.3 + 0.7 * (0.5 + 0.5 * (dist * 18.0 - t * 4.5 * speed_mul).sin());
                let c = if is_rainbow {
                    hsv_to_rgb((dist * 400.0 - t * 100.0 * speed_mul).rem_euclid(360.0), 0.9, 1.0)
                } else {
                    base_rgb
                };
                scale_rgb(c, wave)
            }
            5 | 8 => {
                // Raindrops / Twinkling stars
                let h = ((led_idx as f32 * 12.9898).sin() * 43758.5453).fract().abs();
                let pulse = (0.5 + 0.5 * (t * 2.8 * speed_mul + h * 12.0).sin()).powf(2.2);
                scale_rgb(base_rgb, 0.18 + 0.82 * pulse)
            }
            16 => {
                // Waterfall
                let hue = (ny * 280.0 - t * 120.0 * speed_mul).rem_euclid(360.0);
                hsv_to_rgb(hue, 0.9, 1.0)
            }
            _ => {
                // Travelling highlight for Snake, Trail, Side Scan, Reactive, etc.
                let phase = ((nx + ny * 0.4) * 6.0 - t * 2.8 * speed_mul).sin();
                let factor = 0.4 + 0.6 * (0.5 + 0.5 * phase);
                scale_rgb(base_rgb, factor)
            }
        };

        Color32::from_rgb(
            (r as f32 * bri) as u8,
            (g as f32 * bri) as u8,
            (b as f32 * bri) as u8,
        )
    }

    fn draw_keyboard_widget(&mut self, ui: &mut egui::Ui, interactive_paint: bool) {
        let avail_w = ui.available_width().clamp(520.0, 980.0);
        let scale = avail_w / BOARD_WIDTH;
        let height = BOARD_HEIGHT * scale;

        let (rect, response) =
            ui.allocate_exact_size(Vec2::new(avail_w, height), Sense::click_and_drag());
        let painter = ui.painter_at(rect);

        // Chassis body
        painter.rect(
            rect,
            CornerRadius::same(14),
            Color32::from_rgb(20, 22, 28),
            Stroke::new(1.5_f32, Color32::from_rgb(48, 53, 66)),
            egui::StrokeKind::Inside,
        );

        let t = self.started_at.elapsed().as_secs_f32();
        let to_pos = |x: f32, y: f32| Pos2::new(rect.left() + x * scale, rect.top() + y * scale);
        let to_rect = |x1: f32, y1: f32, x2: f32, y2: f32| {
            Rect::from_min_max(to_pos(x1, y1), to_pos(x2, y2))
        };

        // Mini TFT screen bezel on top-right
        let tft = to_rect(TFT_RECT.0, TFT_RECT.1, TFT_RECT.2, TFT_RECT.3);
        painter.rect(
            tft,
            CornerRadius::same(5),
            Color32::from_rgb(10, 12, 16),
            Stroke::new(1.2_f32, Color32::from_rgb(72, 80, 98)),
            egui::StrokeKind::Inside,
        );
        let inner_tft = tft.shrink(3.0);
        if let Some(tex) = self.preview_textures.get(self.preview_frame_idx) {
            painter.image(
                tex.id(),
                inner_tft,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        } else {
            let now = Local::now();
            painter.rect_filled(inner_tft, CornerRadius::same(3), Color32::from_rgb(14, 24, 38));
            painter.text(
                Pos2::new(inner_tft.center().x, inner_tft.center().y - 5.0 * scale),
                egui::Align2::CENTER_CENTER,
                now.format("%H:%M").to_string(),
                egui::FontId::monospace((15.0 * scale).clamp(10.0, 18.0)),
                Color32::from_rgb(110, 220, 255),
            );
            painter.text(
                Pos2::new(inner_tft.center().x, inner_tft.center().y + 11.0 * scale),
                egui::Align2::CENTER_CENTER,
                format!("{} · VOL {}%", now.format("%d.%m"), self.last_volume),
                egui::FontId::proportional((8.5 * scale).clamp(7.0, 11.0)),
                Color32::from_rgb(160, 175, 195),
            );
        }

        // Rotary knob
        let knob_c = to_pos(KNOB_CENTER.0, KNOB_CENTER.1);
        let knob_r = KNOB_CENTER.2 * scale;
        painter.circle(
            knob_c,
            knob_r,
            Color32::from_rgb(34, 38, 48),
            Stroke::new(1.5_f32, Color32::from_rgb(90, 98, 118)),
        );
        painter.circle_filled(knob_c, knob_r * 0.68, Color32::from_rgb(24, 27, 34));

        // Pointer position for per-key click/drag painting
        let pointer_down = interactive_paint && (response.clicked() || response.dragged());
        let pointer_pos = response.interact_pointer_pos();

        for key in KEYS {
            let krect = to_rect(key.x1, key.y1, key.x2, key.y2);

            if pointer_down {
                if let Some(pos) = pointer_pos {
                    if krect.contains(pos) && key.led_index < PER_KEY_SLOTS {
                        self.per_key_rgb[key.led_index] = if self.eraser_mode {
                            [0, 0, 0]
                        } else {
                            self.brush_rgb
                        };
                    }
                }
            }

            let glow = self.key_preview_color(
                (key.x1 + key.x2) * 0.5,
                (key.y1 + key.y2) * 0.5,
                key.led_index,
                t,
                interactive_paint,
            );

            // Subtle underglow
            let glow_bg = Color32::from_rgba_unmultiplied(glow.r(), glow.g(), glow.b(), 55);
            let cap_fill = Color32::from_rgb(
                (28u16 + (glow.r() as u16 / 5)).min(255) as u8,
                (31u16 + (glow.g() as u16 / 5)).min(255) as u8,
                (39u16 + (glow.b() as u16 / 5)).min(255) as u8,
            );
            let border = Color32::from_rgb(
                (55u16 + (glow.r() as u16 * 3 / 4)).min(255) as u8,
                (60u16 + (glow.g() as u16 * 3 / 4)).min(255) as u8,
                (72u16 + (glow.b() as u16 * 3 / 4)).min(255) as u8,
            );

            let label_pos = if key.is_iso_enter {
                // Authentic inverted-L ISO Return keycap (top bar + narrower bottom leg)
                let top_rect = to_rect(key.x1, key.y1, key.x2, 164.0);
                let bot_rect = to_rect(641.0, 158.0, key.x2, key.y2);
                painter.rect_filled(top_rect.expand(1.5), CornerRadius::same(6), glow_bg);
                painter.rect_filled(bot_rect.expand(1.5), CornerRadius::same(6), glow_bg);
                painter.rect(
                    top_rect,
                    CornerRadius::same(5),
                    cap_fill,
                    Stroke::new(1.3_f32, border),
                    egui::StrokeKind::Inside,
                );
                painter.rect(
                    bot_rect,
                    CornerRadius::same(5),
                    cap_fill,
                    Stroke::new(1.3_f32, border),
                    egui::StrokeKind::Inside,
                );
                // Seamless interior bridge between top and bottom halves
                let bridge = Rect::from_min_max(
                    Pos2::new(bot_rect.left() + 1.5, top_rect.bottom() - 4.0),
                    Pos2::new(bot_rect.right() - 1.5, bot_rect.top() + 5.0),
                );
                painter.rect_filled(bridge, CornerRadius::ZERO, cap_fill);
                Pos2::new(top_rect.center().x, top_rect.center().y)
            } else {
                painter.rect_filled(krect.expand(1.5), CornerRadius::same(6), glow_bg);
                painter.rect(
                    krect,
                    CornerRadius::same(5),
                    cap_fill,
                    Stroke::new(1.3_f32, border),
                    egui::StrokeKind::Inside,
                );
                krect.center()
            };

            let label = if self.saved.german_legends {
                key.label_de
            } else {
                key.label_en
            };
            let font_sz = if label.len() > 3 {
                (9.0 * scale).clamp(7.5, 11.0)
            } else {
                (11.5 * scale).clamp(8.5, 13.5)
            };
            let text_col = if glow.r() as u16 + glow.g() as u16 + glow.b() as u16 > 160 {
                Color32::from_rgb(245, 248, 255)
            } else {
                Color32::from_rgb(175, 182, 198)
            };
            painter.text(
                label_pos,
                egui::Align2::CENTER_CENTER,
                label,
                egui::FontId::proportional(font_sz),
                text_col,
            );
        }
    }

    // ── Tabs ──────────────────────────────────────────────────────────────────

    fn ui_lighting_tab(&mut self, ui: &mut egui::Ui) {
        self.draw_keyboard_widget(ui, false);
        ui.add_space(10.0);

        let connected = self.connected_device.is_some();
        let uploading = self.upload_cancel.is_some();

        ui.columns(2, |cols| {
            // Left column: Profile + Effect grid
            card(&mut cols[0], "Lichtmodus & Profil", |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Hardware-Profil:").color(Color32::from_rgb(175, 184, 200)));
                    for slot in 0..3u8 {
                        let selected = self.active_board == slot;
                        if ui
                            .selectable_label(selected, format!("Profil {}", slot + 1))
                            .clicked()
                            && !selected
                        {
                            self.active_board = slot;
                            if connected && !uploading {
                                self.busy = true;
                                let cached = self.saved.color_table_for(slot);
                                let _ = self.cmd_tx.send(WorkerCmd::ReadProfile {
                                    board: slot,
                                    cached_colors: cached,
                                });
                            }
                        }
                    }
                });
                ui.add_space(8.0);

                egui::Grid::new("effects_grid")
                    .num_columns(3)
                    .spacing([6.0, 6.0])
                    .show(ui, |ui| {
                        for (i, eff) in EFFECTS.iter().enumerate() {
                            let selected = !self.lighting.per_key_mode && self.lighting.effect == eff.id;
                            let btn = egui::Button::new(
                                RichText::new(eff.name_de).size(12.5).color(if selected {
                                    Color32::WHITE
                                } else {
                                    Color32::from_rgb(205, 212, 224)
                                }),
                            )
                            .min_size(Vec2::new(124.0, 30.0))
                            .fill(if selected {
                                Color32::from_rgb(38, 108, 225)
                            } else {
                                Color32::from_rgb(32, 36, 46)
                            })
                            .stroke(Stroke::new(
                                1.0_f32,
                                if selected {
                                    Color32::from_rgb(95, 165, 255)
                                } else {
                                    Color32::from_rgb(52, 58, 72)
                                },
                            ))
                            .corner_radius(CornerRadius::same(7));

                            if ui.add(btn).clicked() {
                                self.lighting.effect = eff.id;
                                self.lighting.per_key_mode = false;
                                if eff.id != 0 && self.lighting.brightness == 0 {
                                    self.lighting.brightness = 20;
                                }
                            }
                            if (i + 1) % 3 == 0 {
                                ui.end_row();
                            }
                        }
                    });
            });

            // Right column: Brightness, Speed, Color, Apply
            card(&mut cols[1], "Helligkeit, Tempo & Farbe", |ui| {
                let cur_eff = effect_info(self.lighting.effect).unwrap_or(&EFFECTS[1]);

                // Brightness
                ui.horizontal(|ui| {
                    ui.label("Helligkeit:");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("{}% ({}/20)", self.lighting.brightness as u32 * 5, self.lighting.brightness))
                                .strong()
                                .color(Color32::from_rgb(130, 200, 255)),
                        );
                    });
                });
                ui.add_enabled(
                    self.lighting.effect != 0,
                    egui::Slider::new(&mut self.lighting.brightness, 0..=20).show_value(false),
                );
                ui.horizontal(|ui| {
                    for (label, val) in [("Aus", 0u8), ("20%", 4), ("40%", 8), ("60%", 12), ("80%", 16), ("100%", 20)] {
                        if ui
                            .add_enabled(
                                self.lighting.effect != 0,
                                egui::Button::new(RichText::new(label).size(11.0))
                                    .fill(if self.lighting.brightness == val {
                                        Color32::from_rgb(44, 96, 185)
                                    } else {
                                        Color32::from_rgb(35, 39, 49)
                                    })
                                    .corner_radius(CornerRadius::same(5)),
                            )
                            .clicked()
                        {
                            self.lighting.brightness = val;
                        }
                    }
                });

                ui.add_space(10.0);

                // Speed
                ui.horizontal(|ui| {
                    ui.label("Geschwindigkeit:");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("Stufe {} / 5", self.lighting.speed + 1))
                                .strong()
                                .color(Color32::from_rgb(130, 200, 255)),
                        );
                    });
                });
                ui.add_enabled(
                    cur_eff.has_speed,
                    egui::Slider::new(&mut self.lighting.speed, 0..=4).show_value(false),
                );

                ui.add_space(10.0);
                ui.separator();
                ui.add_space(6.0);

                // Colors
                if cur_eff.fixed_color {
                    ui.label(
                        RichText::new(format!(
                            "„{}“ verwendet eigene eingebaute Farben.",
                            cur_eff.name_de
                        ))
                        .color(Color32::from_rgb(155, 165, 182)),
                    );
                } else {
                    ui.label("Hardware-Farbpalette:");
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        for sw in PALETTE_SWATCHES {
                            let selected =
                                !self.lighting.use_custom_rgb && self.lighting.palette_index == sw.index;
                            let (r, resp) = ui.allocate_exact_size(Vec2::new(34.0, 28.0), Sense::click());
                            let p = ui.painter();
                            if sw.is_multicolor {
                                // Mini rainbow bar
                                let colors = [
                                    Color32::from_rgb(255, 65, 65),
                                    Color32::from_rgb(255, 220, 40),
                                    Color32::from_rgb(50, 225, 110),
                                    Color32::from_rgb(45, 160, 255),
                                    Color32::from_rgb(220, 65, 255),
                                ];
                                let w = r.width() / colors.len() as f32;
                                for (idx, col) in colors.iter().enumerate() {
                                    let seg = Rect::from_min_max(
                                        Pos2::new(r.left() + idx as f32 * w, r.top() + 2.0),
                                        Pos2::new(r.left() + (idx + 1) as f32 * w, r.bottom() - 2.0),
                                    );
                                    p.rect_filled(seg, CornerRadius::same(2), *col);
                                }
                            } else {
                                p.rect_filled(
                                    r.shrink(2.0),
                                    CornerRadius::same(6),
                                    Color32::from_rgb(sw.rgb[0], sw.rgb[1], sw.rgb[2]),
                                );
                            }
                            let stroke = if selected {
                                Stroke::new(2.5_f32, Color32::WHITE)
                            } else {
                                Stroke::new(1.0_f32, Color32::from_rgb(70, 76, 92))
                            };
                            p.rect_stroke(r, CornerRadius::same(7), stroke, egui::StrokeKind::Inside);

                            if resp.on_hover_text(sw.name_de).clicked() {
                                self.lighting.use_custom_rgb = false;
                                self.lighting.palette_index = sw.index;
                            }
                        }
                    });

                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut self.lighting.use_custom_rgb, "Eigene RGB-Farbe:");
                        let mut col = Color32::from_rgb(
                            self.lighting.custom_rgb[0],
                            self.lighting.custom_rgb[1],
                            self.lighting.custom_rgb[2],
                        );
                        if ui.color_edit_button_srgba(&mut col).changed() {
                            self.lighting.custom_rgb = [col.r(), col.g(), col.b()];
                            self.lighting.use_custom_rgb = true;
                            self.hex_input = format!("#{:02X}{:02X}{:02X}", col.r(), col.g(), col.b());
                        }
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut self.hex_input)
                                .desired_width(78.0)
                                .font(egui::TextStyle::Monospace),
                        );
                        if resp.changed() {
                            if let Some(rgb) = parse_hex_color(&self.hex_input) {
                                self.lighting.custom_rgb = rgb;
                                self.lighting.use_custom_rgb = true;
                            }
                        }
                    });
                }

                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    let apply_btn = egui::Button::new(
                        RichText::new("✓ Auf Tastatur anwenden").strong().size(13.5).color(Color32::WHITE),
                    )
                    .fill(Color32::from_rgb(36, 118, 238))
                    .min_size(Vec2::new(190.0, 36.0))
                    .corner_radius(CornerRadius::same(8));

                    if ui.add_enabled(connected && !self.busy && !uploading, apply_btn).clicked() {
                        self.send_apply_lighting();
                    }

                    if ui
                        .add_enabled(
                            connected && !self.busy && !uploading,
                            egui::Button::new("Von Tastatur lesen")
                                .min_size(Vec2::new(135.0, 36.0))
                                .corner_radius(CornerRadius::same(8)),
                        )
                        .clicked()
                    {
                        self.busy = true;
                        let cached = self.saved.color_table_for(self.active_board);
                        let _ = self.cmd_tx.send(WorkerCmd::ReadProfile {
                            board: self.active_board,
                            cached_colors: cached,
                        });
                    }
                });
            });
        });
    }

    fn ui_per_key_tab(&mut self, ui: &mut egui::Ui) {
        ui.label(
            RichText::new("Klicke oder ziehe mit der Maus über die Tasten, um jede Taste einzeln einzufärben.")
                .color(Color32::from_rgb(175, 184, 200)),
        );
        ui.add_space(6.0);

        self.draw_keyboard_widget(ui, true);
        ui.add_space(10.0);

        let connected = self.connected_device.is_some();
        let uploading = self.upload_cancel.is_some();

        card(ui, "Gespeicherte Profile (1 Klick = direkt auf Tastatur laden)", |ui| {
            let mut load_idx: Option<usize> = None;
            let mut delete_idx: Option<usize> = None;

            ui.horizontal_wrapped(|ui| {
                for (idx, prof) in self.saved.saved_profiles.iter().enumerate() {
                    let is_active = self.active_profile_name.as_deref() == Some(prof.name.as_str());
                    let is_blade = prof.name.contains("Blade Runner");

                    let fill = if is_active {
                        Color32::from_rgb(38, 108, 225)
                    } else if is_blade {
                        Color32::from_rgb(138, 22, 118)
                    } else {
                        Color32::from_rgb(34, 38, 48)
                    };
                    let stroke_col = if is_active {
                        Color32::from_rgb(115, 185, 255)
                    } else if is_blade {
                        Color32::from_rgb(0, 215, 255)
                    } else {
                        Color32::from_rgb(58, 64, 80)
                    };

                    let label = if is_blade {
                        format!("🌆 {}", prof.name)
                    } else {
                        format!("▶ {}", prof.name)
                    };
                    let btn = egui::Button::new(RichText::new(label).strong().color(Color32::WHITE))
                        .fill(fill)
                        .stroke(Stroke::new(1.0_f32, stroke_col))
                        .corner_radius(CornerRadius::same(7))
                        .min_size(Vec2::new(0.0, 30.0));

                    if ui
                        .add_enabled(!self.busy && !uploading, btn)
                        .on_hover_text("Klicken lädt dieses Profil direkt in die Tastatur")
                        .clicked()
                    {
                        load_idx = Some(idx);
                    }

                    // Allow deleting custom profiles (keep at least 1 profile)
                    if self.saved.saved_profiles.len() > 1 && idx >= 3 {
                        if ui
                            .add(
                                egui::Button::new(RichText::new("✖").size(11.0).color(Color32::from_rgb(220, 120, 120)))
                                    .fill(Color32::from_rgb(32, 26, 32))
                                    .corner_radius(CornerRadius::same(5)),
                            )
                            .on_hover_text("Profil löschen")
                            .clicked()
                        {
                            delete_idx = Some(idx);
                        }
                    }
                }
            });

            if let Some(idx) = load_idx {
                if let Some(prof) = self.saved.saved_profiles.get(idx).cloned() {
                    let mut arr = [[0u8; 3]; PER_KEY_SLOTS];
                    for (i, c) in prof.colors.iter().take(PER_KEY_SLOTS).enumerate() {
                        arr[i] = *c;
                    }
                    self.per_key_rgb = arr;
                    self.lighting.brightness = prof.brightness.clamp(4, 20);
                    self.active_profile_name = Some(prof.name.clone());
                    if connected {
                        self.send_apply_per_key();
                        self.set_status(
                            StatusKind::Info,
                            format!("Lade Profil „{}“ direkt auf die Tastatur…", prof.name),
                        );
                    } else {
                        self.set_status(
                            StatusKind::Info,
                            format!("Profil „{}“ in Vorschau geladen (keine Tastatur verbunden).", prof.name),
                        );
                    }
                }
            }

            if let Some(idx) = delete_idx {
                if idx < self.saved.saved_profiles.len() {
                    let removed = self.saved.saved_profiles.remove(idx);
                    self.saved.save();
                    self.set_status(StatusKind::Info, format!("Profil „{}“ gelöscht.", removed.name));
                }
            }

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label("Aktuelles Layout speichern als:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.new_profile_name)
                        .hint_text("z. B. Arbeit, Nacht, Cyberpunk…")
                        .desired_width(210.0),
                );
                let can_save = !self.new_profile_name.trim().is_empty();
                if ui.add_enabled(can_save, egui::Button::new("💾 Profil speichern")).clicked() {
                    let name = self.new_profile_name.trim().to_string();
                    let entry = crate::system::NamedPerKeyProfile {
                        name: name.clone(),
                        colors: self.per_key_rgb.to_vec(),
                        brightness: self.lighting.brightness.clamp(4, 20),
                    };
                    if let Some(existing) = self.saved.saved_profiles.iter_mut().find(|p| p.name == name) {
                        *existing = entry;
                    } else {
                        self.saved.saved_profiles.push(entry);
                    }
                    self.active_profile_name = Some(name.clone());
                    self.new_profile_name.clear();
                    self.saved.save();
                    self.set_status(StatusKind::Ok, format!("Profil „{name}“ gespeichert."));
                }
            });
        });

        ui.add_space(8.0);

        card(ui, "Tasten bemalen & direkt auf Tastatur laden", |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("Pinselfarbe:");
                let mut col = Color32::from_rgb(self.brush_rgb[0], self.brush_rgb[1], self.brush_rgb[2]);
                if ui.color_edit_button_srgba(&mut col).changed() {
                    self.brush_rgb = [col.r(), col.g(), col.b()];
                    self.eraser_mode = false;
                }
                for sw in PALETTE_SWATCHES.iter().take(7) {
                    let (r, resp) = ui.allocate_exact_size(Vec2::new(24.0, 24.0), Sense::click());
                    ui.painter().rect_filled(
                        r.shrink(2.0),
                        CornerRadius::same(5),
                        Color32::from_rgb(sw.rgb[0], sw.rgb[1], sw.rgb[2]),
                    );
                    if !self.eraser_mode && self.brush_rgb == sw.rgb {
                        ui.painter().rect_stroke(
                            r,
                            CornerRadius::same(6),
                            Stroke::new(2.0_f32, Color32::WHITE),
                            egui::StrokeKind::Inside,
                        );
                    }
                    if resp.on_hover_text(sw.name_de).clicked() {
                        self.brush_rgb = sw.rgb;
                        self.eraser_mode = false;
                    }
                }
                ui.separator();
                ui.toggle_value(&mut self.eraser_mode, "Radierer (Taste aus)");
                if ui.button("Alle füllen").clicked() {
                    for slot in &mut self.per_key_rgb {
                        *slot = self.brush_rgb;
                    }
                    self.active_profile_name = None;
                }
                if ui.button("Alle aus").clicked() {
                    self.per_key_rgb = [[0, 0, 0]; PER_KEY_SLOTS];
                    self.active_profile_name = None;
                }
            });

            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let btn = egui::Button::new(
                    RichText::new("⬆ Auf Tastatur laden")
                        .strong()
                        .size(14.0)
                        .color(Color32::WHITE),
                )
                .fill(Color32::from_rgb(36, 118, 238))
                .min_size(Vec2::new(220.0, 38.0))
                .corner_radius(CornerRadius::same(8));

                if ui.add_enabled(connected && !self.busy && !uploading, btn).clicked() {
                    self.send_apply_per_key();
                }

                ui.add_space(8.0);
                ui.label(
                    RichText::new(format!("Helligkeit: {}%", self.lighting.brightness.max(4) as u32 * 5))
                        .color(Color32::from_rgb(160, 170, 190)),
                );
                ui.add(egui::Slider::new(&mut self.lighting.brightness, 4..=20).show_value(false));
            });
        });
    }

    fn ui_display_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        // Handle drag & drop of images/GIFs onto the window
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if let Some(file) = dropped.first() {
            if let Some(path) = file.path.clone() {
                self.load_media_path(path);
            }
        }

        self.rebuild_preview_textures(ctx);

        // Animate GIF preview
        if self.preview_playing && self.preview_textures.len() > 1 {
            let interval = Duration::from_millis(self.gif_delay_ms.max(25) as u64);
            if self.preview_last_tick.elapsed() >= interval {
                self.preview_frame_idx = (self.preview_frame_idx + 1) % self.preview_textures.len();
                self.preview_last_tick = Instant::now();
            }
            ctx.request_repaint_after(Duration::from_millis(16));
        }

        let connected = self.connected_device.is_some();
        let uploading = self.upload_cancel.is_some();

        ui.columns(2, |cols| {
            // Left: TFT Screen Bezel Preview
            card(&mut cols[0], "TFT-Vorschau (320 × 172 · RGB565)", |ui| {
                ui.vertical_centered(|ui| {
                    let preview_w = ui.available_width().clamp(320.0, 440.0);
                    let preview_h = preview_w * (DISPLAY_HEIGHT as f32 / DISPLAY_WIDTH as f32);

                    let bezel = ui.allocate_exact_size(
                        Vec2::new(preview_w + 18.0, preview_h + 18.0),
                        Sense::drag(),
                    );
                    let p = ui.painter();
                    p.rect(
                        bezel.0,
                        CornerRadius::same(12),
                        Color32::from_rgb(12, 14, 18),
                        Stroke::new(2.0_f32, Color32::from_rgb(65, 72, 90)),
                        egui::StrokeKind::Inside,
                    );
                    let screen_rect = bezel.0.shrink(9.0);

                    if let Some(tex) = self.preview_textures.get(self.preview_frame_idx) {
                        p.image(
                            tex.id(),
                            screen_rect,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                        // Drag to pan in Cover mode
                        if self.crop.fit == FitMode::Cover && bezel.1.dragged() {
                            let d = bezel.1.drag_delta();
                            self.crop.pan_x = (self.crop.pan_x - d.x / preview_w).clamp(0.0, 1.0);
                            self.crop.pan_y = (self.crop.pan_y - d.y / preview_h).clamp(0.0, 1.0);
                        }
                    } else {
                        p.rect_filled(screen_rect, CornerRadius::same(4), Color32::from_rgb(18, 22, 30));
                        p.text(
                            screen_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            "Bild oder GIF hierher ziehen\noder rechts eine Datei auswählen\n(PNG, JPG, WebP, BMP, GIF)",
                            egui::FontId::proportional(13.5),
                            Color32::from_rgb(140, 150, 170),
                        );
                    }
                });

                ui.add_space(8.0);
                if let Some(media) = self.media.as_ref() {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(&media.path_label)
                                .strong()
                                .color(Color32::from_rgb(215, 225, 240)),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!(
                                    "{} / {} Frames",
                                    media.source_frames.len(),
                                    DISPLAY_MAX_FRAMES
                                ))
                                .color(Color32::from_rgb(135, 195, 255)),
                            );
                        });
                    });

                    if media.is_animated() {
                        ui.add_space(4.0);
                        let max_idx = media.source_frames.len().saturating_sub(1);
                        ui.horizontal(|ui| {
                            if ui
                                .button(if self.preview_playing { "⏸ Pause" } else { "▶ Play" })
                                .clicked()
                            {
                                self.preview_playing = !self.preview_playing;
                            }
                            ui.add(
                                egui::Slider::new(&mut self.preview_frame_idx, 0..=max_idx)
                                    .prefix("Frame "),
                            );
                        });
                    }
                }
            });

            // Right: Media Controls & Upload
            card(&mut cols[1], "Bild / GIF laden & übertragen", |ui| {
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !uploading,
                            egui::Button::new(RichText::new("📂 Bild / GIF wählen…").strong())
                                .min_size(Vec2::new(170.0, 34.0))
                                .corner_radius(CornerRadius::same(7)),
                        )
                        .clicked()
                    {
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("Bilder & GIFs", &["png", "jpg", "jpeg", "bmp", "webp", "gif"])
                            .pick_file()
                        {
                            self.load_media_path(path);
                        }
                    }

                    if ui
                        .add_enabled(
                            !uploading,
                            egui::Button::new("Testbild erzeugen")
                                .min_size(Vec2::new(130.0, 34.0))
                                .corner_radius(CornerRadius::same(7)),
                        )
                        .clicked()
                    {
                        self.media = Some(generate_sample_banner());
                        self.crop = CropParams::default();
                        self.last_rendered_crop = None;
                        self.preview_frame_idx = 0;
                        self.set_status(StatusKind::Ok, "Test-Farbverlauf geladen.");
                    }
                });

                ui.add_space(10.0);
                ui.separator();
                ui.add_space(6.0);

                ui.label("Darstellung & Ausschnitt:");
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.crop.fit, FitMode::Cover, "Ausfüllen (Zuschneiden)");
                    ui.selectable_value(&mut self.crop.fit, FitMode::Contain, "Einpassen (Letterbox)");
                });

                if self.crop.fit == FitMode::Cover {
                    ui.add_space(6.0);
                    ui.add(egui::Slider::new(&mut self.crop.zoom, 1.0..=8.0).text("Zoom"));
                    ui.add(egui::Slider::new(&mut self.crop.pan_x, 0.0..=1.0).text("Horizontal"));
                    ui.add(egui::Slider::new(&mut self.crop.pan_y, 0.0..=1.0).text("Vertikal"));
                    if ui.small_button("Ausschnitt zurücksetzen").clicked() {
                        self.crop.zoom = 1.0;
                        self.crop.pan_x = 0.5;
                        self.crop.pan_y = 0.5;
                    }
                }

                if self.media.as_ref().is_some_and(|m| m.is_animated()) {
                    ui.add_space(8.0);
                    ui.add(
                        egui::Slider::new(&mut self.gif_delay_ms, 30..=1000)
                            .text("Frame-Intervall (ms)"),
                    );
                }

                ui.add_space(12.0);
                ui.separator();
                ui.add_space(8.0);

                if let Some(prog) = self.upload_progress.as_ref() {
                    let frac = if prog.total_chunks == 0 {
                        0.0
                    } else {
                        prog.chunk as f32 / prog.total_chunks as f32
                    };
                    ui.add(
                        egui::ProgressBar::new(frac)
                            .text(format!(
                                "Frame {}/{} · Paket {}/{} ({:.0}%)",
                                prog.frame,
                                prog.total_frames,
                                prog.chunk,
                                prog.total_chunks,
                                frac * 100.0
                            ))
                            .animate(true),
                    );
                    ui.add_space(8.0);
                    if ui
                        .add(
                            egui::Button::new(RichText::new("✖ Upload abbrechen").color(Color32::WHITE))
                                .fill(Color32::from_rgb(195, 55, 65))
                                .min_size(Vec2::new(160.0, 34.0))
                                .corner_radius(CornerRadius::same(7)),
                        )
                        .clicked()
                    {
                        if let Some(flag) = self.upload_cancel.as_ref() {
                            flag.store(true, Ordering::Relaxed);
                        }
                    }
                } else {
                    if let Some(media) = self.media.as_ref() {
                        let est_secs = media.source_frames.len() * 12;
                        ui.label(
                            RichText::new(format!(
                                "Transfergröße: {} × 215 Pakete (~{} s geschätzte Dauer)",
                                media.source_frames.len(),
                                est_secs
                            ))
                            .size(11.5)
                            .color(Color32::from_rgb(155, 165, 182)),
                        );
                        ui.add_space(6.0);
                    }

                    let upload_btn = egui::Button::new(
                        RichText::new("⬆ Auf Tastatur-Display übertragen")
                            .strong()
                            .size(13.5)
                            .color(Color32::WHITE),
                    )
                    .fill(Color32::from_rgb(36, 118, 238))
                    .min_size(Vec2::new(250.0, 38.0))
                    .corner_radius(CornerRadius::same(8));

                    if ui
                        .add_enabled(connected && self.media.is_some() && !self.busy, upload_btn)
                        .clicked()
                    {
                        self.start_display_upload();
                    }
                }
            });
        });
    }

    fn ui_clock_device_tab(&mut self, ui: &mut egui::Ui) {
        let now = Local::now();
        let weekday_de = match now.weekday() {
            chrono::Weekday::Mon => "Montag",
            chrono::Weekday::Tue => "Dienstag",
            chrono::Weekday::Wed => "Mittwoch",
            chrono::Weekday::Thu => "Donnerstag",
            chrono::Weekday::Fri => "Freitag",
            chrono::Weekday::Sat => "Samstag",
            chrono::Weekday::Sun => "Sonntag",
        };
        let connected = self.connected_device.is_some();
        let uploading = self.upload_cancel.is_some();

        ui.columns(2, |cols| {
            card(&mut cols[0], "Uhrzeit & System-Lautstärke (Command 0x0B)", |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(now.format("%H:%M:%S").to_string())
                            .monospace()
                            .size(42.0)
                            .strong()
                            .color(Color32::from_rgb(115, 215, 255)),
                    );
                    ui.label(
                        RichText::new(format!("{}, {}", weekday_de, now.format("%d.%m.%Y")))
                            .size(15.0)
                            .color(Color32::from_rgb(190, 200, 218)),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!("System-Lautstärke: {}%", self.last_volume))
                            .size(13.0)
                            .color(Color32::from_rgb(150, 165, 185)),
                    );
                    ui.add_space(12.0);

                    let sync_btn = egui::Button::new(
                        RichText::new("🕒 Uhr & Lautstärke jetzt synchronisieren")
                            .strong()
                            .size(13.5)
                            .color(Color32::WHITE),
                    )
                    .fill(Color32::from_rgb(36, 118, 238))
                    .min_size(Vec2::new(280.0, 38.0))
                    .corner_radius(CornerRadius::same(8));

                    if ui.add_enabled(connected && !uploading, sync_btn).clicked() {
                        self.send_sync_clock();
                    }
                });

                ui.add_space(12.0);
                ui.separator();
                ui.add_space(6.0);

                if ui
                    .checkbox(
                        &mut self.saved.auto_sync_clock,
                        "Automatisch synchronisieren (beim Start, 1× täglich & bei Lautstärkeänderung)",
                    )
                    .changed()
                {
                    self.saved.save();
                }
                if ui
                    .checkbox(
                        &mut self.saved.sync_volume_with_clock,
                        "Linux-Lautstärke (PipeWire/PulseAudio) mit übertragen",
                    )
                    .changed()
                {
                    self.saved.save();
                }
                if ui
                    .checkbox(
                        &mut self.saved.german_legends,
                        "Deutsche ISO-DE Tastenbeschriftung in der Vorschau",
                    )
                    .changed()
                {
                    self.saved.save();
                }

                ui.add_space(8.0);
                ui.label(
                    RichText::new(format!("Letzte Synchronisierung: {}", self.last_clock_sync_label))
                        .size(11.5)
                        .color(Color32::from_rgb(145, 155, 172)),
                );
            });

            card(&mut cols[1], "Geräte-Diagnose & udev-Regel", |ui| {
                if let Some(dev) = self.connected_device.as_ref() {
                    egui::Grid::new("dev_info_grid")
                        .num_columns(2)
                        .spacing([12.0, 5.0])
                        .show(ui, |ui| {
                            ui.label("Modell:");
                            ui.label(RichText::new(&dev.model_label).strong());
                            ui.end_row();

                            ui.label("USB-Name:");
                            ui.label(&dev.name);
                            ui.end_row();

                            ui.label("USB VID:PID:");
                            ui.monospace(format!("{:04X}:{:04X}", dev.vid, dev.pid));
                            ui.end_row();

                            ui.label("HID-Pfad:");
                            ui.monospace(dev.dev_path.display().to_string());
                            ui.end_row();

                            if !dev.phys.is_empty() {
                                ui.label("USB-Port:");
                                ui.monospace(&dev.phys);
                                ui.end_row();
                            }

                            ui.label("Protokoll:");
                            ui.label("Report 0x09 (520B Feature Report)");
                            ui.end_row();

                            if let Some(fw) = self.firmware.as_ref() {
                                ui.label("Geräte-Signatur (Psd):");
                                ui.monospace(fw.psd_hex());
                                ui.end_row();

                                ui.label("Firmware-Code:");
                                ui.monospace(&fw.version_hex);
                                ui.end_row();
                            }
                        });
                } else {
                    ui.label(
                        RichText::new("Keine kompatible Tastatur verbunden.")
                            .color(Color32::from_rgb(245, 150, 120)),
                    );
                }

                if !self.all_devices.is_empty() {
                    ui.add_space(10.0);
                    ui.label(RichText::new("Erkannte 258A-Interfaces:").strong());
                    for d in &self.all_devices {
                        let col = if d.supported {
                            Color32::from_rgb(95, 220, 130)
                        } else {
                            Color32::from_rgb(145, 155, 170)
                        };
                        ui.label(
                            RichText::new(format!(
                                "• {} ({:04X}:{:04X}) — {}",
                                d.dev_path.display(),
                                d.vid,
                                d.pid,
                                d.detail
                            ))
                            .size(11.5)
                            .color(col),
                        );
                    }
                }

                ui.add_space(10.0);
                ui.separator();
                ui.add_space(6.0);
                ui.label(RichText::new("Dauerhafter Zugriff ohne Root (udev):").strong());
                let mut rule = String::from(
                    "KERNEL==\"hidraw*\", SUBSYSTEM==\"hidraw\", ATTRS{idVendor}==\"258a\", ATTRS{idProduct}==\"01bf\", MODE=\"0660\", TAG+=\"uaccess\"",
                );
                ui.add(
                    egui::TextEdit::multiline(&mut rule)
                        .desired_rows(2)
                        .desired_width(f32::INFINITY)
                        .font(egui::TextStyle::Monospace),
                );
                ui.label(
                    RichText::new("Speichern unter /etc/udev/rules.d/99-rk-s98.rules, dann udevadm reload.")
                        .size(11.0)
                        .color(Color32::from_rgb(145, 155, 172)),
                );
            });
        });
    }
}

impl eframe::App for RkStudioApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_events();
        self.tick_background_sync();

        // Keep animations & live clock smooth
        if self.tab == Tab::Lighting && self.lighting.effect > 1 {
            ctx.request_repaint_after(Duration::from_millis(33));
        } else {
            ctx.request_repaint_after(Duration::from_millis(500));
        }

        // Top Navigation & Status Header
        egui::TopBottomPanel::top("top_bar")
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgb(18, 20, 26))
                    .inner_margin(egui::Margin::symmetric(16, 10))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(38, 42, 54))),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("RK Studio")
                            .size(19.0)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.add_space(6.0);

                    // Connection pill
                    let (dot_col, badge_text) = match self.connected_device.as_ref() {
                        Some(dev) => (
                            Color32::from_rgb(65, 220, 120),
                            format!("{} · {}", dev.display_title(), dev.node),
                        ),
                        None => (
                            Color32::from_rgb(240, 95, 95),
                            "Nicht verbunden".to_string(),
                        ),
                    };
                    egui::Frame::new()
                        .fill(Color32::from_rgb(28, 32, 42))
                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(52, 58, 74)))
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(egui::Margin::symmetric(10, 4))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let (r, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                                ui.painter().circle_filled(r.center(), 4.0, dot_col);
                                ui.label(RichText::new(badge_text).size(12.0));
                            });
                        });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(
                                self.upload_cancel.is_none(),
                                egui::Button::new("🔄 Neu verbinden")
                                    .corner_radius(CornerRadius::same(6)),
                            )
                            .clicked()
                        {
                            self.send_reconnect();
                        }
                        if ui
                            .add_enabled(
                                self.connected_device.is_some() && self.upload_cancel.is_none(),
                                egui::Button::new("🕒 Uhr Sync")
                                    .corner_radius(CornerRadius::same(6)),
                            )
                            .clicked()
                        {
                            self.send_sync_clock();
                        }
                    });
                });

                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    for (tab, label) in [
                        (Tab::Lighting, "✨ Beleuchtung & Modi"),
                        (Tab::PerKey, "🎨 Tasten-Farben"),
                        (Tab::Display, "🖼 TFT-Display (320×172)"),
                        (Tab::ClockDevice, "🕒 Uhr & Gerät"),
                    ] {
                        let active = self.tab == tab;
                        let btn = egui::Button::new(
                            RichText::new(label).size(13.0).color(if active {
                                Color32::WHITE
                            } else {
                                Color32::from_rgb(175, 184, 200)
                            }),
                        )
                        .fill(if active {
                            Color32::from_rgb(38, 108, 225)
                        } else {
                            Color32::from_rgb(26, 29, 38)
                        })
                        .corner_radius(CornerRadius::same(7))
                        .min_size(Vec2::new(0.0, 30.0));
                        if ui.add(btn).clicked() {
                            self.tab = tab;
                        }
                    }
                });
            });

        // Bottom Status Bar
        egui::TopBottomPanel::bottom("status_bar")
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgb(16, 18, 24))
                    .inner_margin(egui::Margin::symmetric(16, 7))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(36, 40, 52))),
            )
            .show(ctx, |ui| {
                let col = match self.status_kind {
                    StatusKind::Info => Color32::from_rgb(155, 175, 205),
                    StatusKind::Ok => Color32::from_rgb(100, 225, 145),
                    StatusKind::Err => Color32::from_rgb(255, 120, 120),
                };
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&self.status_text).size(12.0).color(col));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new("Report 0x09 · 520B · Pure Rust Linux")
                                .size(11.0)
                                .color(Color32::from_rgb(105, 114, 132)),
                        );
                    });
                });
            });

        // Main Workspace
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgb(13, 15, 20))
                    .inner_margin(egui::Margin::same(16)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| match self.tab {
                    Tab::Lighting => self.ui_lighting_tab(ui),
                    Tab::PerKey => self.ui_per_key_tab(ui),
                    Tab::Display => self.ui_display_tab(ui, ctx),
                    Tab::ClockDevice => self.ui_clock_device_tab(ui),
                });
            });
    }
}

// ── Helpers ───────────────────────────────────────────────────────────────────

fn card(ui: &mut egui::Ui, title: &str, add_contents: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(Color32::from_rgb(21, 24, 32))
        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(42, 47, 60)))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(title)
                    .size(14.5)
                    .strong()
                    .color(Color32::from_rgb(228, 234, 245)),
            );
            ui.add_space(8.0);
            add_contents(ui);
        });
}

fn apply_dark_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = Color32::from_rgb(13, 15, 20);
    visuals.panel_fill = Color32::from_rgb(13, 15, 20);
    visuals.widgets.inactive.bg_fill = Color32::from_rgb(32, 36, 46);
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(44, 50, 65);
    visuals.widgets.active.bg_fill = Color32::from_rgb(38, 108, 225);
    visuals.selection.bg_fill = Color32::from_rgb(38, 108, 225);
    ctx.set_visuals(visuals);
}

fn parse_hex_color(s: &str) -> Option<[u8; 3]> {
    let hex = s.trim().trim_start_matches('#');
    if hex.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some([r, g, b])
}

fn scale_rgb(rgb: [u8; 3], factor: f32) -> [u8; 3] {
    [
        (rgb[0] as f32 * factor).clamp(0.0, 255.0) as u8,
        (rgb[1] as f32 * factor).clamp(0.0, 255.0) as u8,
        (rgb[2] as f32 * factor).clamp(0.0, 255.0) as u8,
    ]
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> [u8; 3] {
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match h as u32 {
        0..=59 => (c, x, 0.0),
        60..=119 => (x, c, 0.0),
        120..=179 => (0.0, c, x),
        180..=239 => (0.0, x, c),
        240..=299 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [
        ((r + m) * 255.0).round() as u8,
        ((g + m) * 255.0).round() as u8,
        ((b + m) * 255.0).round() as u8,
    ]
}
