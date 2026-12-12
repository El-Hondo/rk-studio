//! Verified 520-byte Report `0x09` HID protocol for the Royal Kludge RK-S98RGB ISO (`258a:01bf`).
//!
//! All commands use 520-byte Feature Reports (`HIDIOCSFEATURE` / `HIDIOCGFEATURE`) on Report ID `0x09`:
//!   `[0] = 0x09` (Report ID)
//!   `[1] = command`
//!   `[2] = flag / status` (0 for normal ops, 1 for `0x82` info query)
//!   `[3] = profile_slot` (0..=2) or `frame_index` (for `0x0C`)
//!   `[4] = packet_count` (1) or `chunk_index` (for `0x0C`)
//!   `[5] = packet_index` (0) or `checksum` (for `0x0C`)
//!   `[6..8] = payload_len` (little-endian u16)
//!   `[8..8+len] = payload` (zero-padded to 520 bytes)

use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use chrono::{DateTime, Datelike, Local, Timelike};

use crate::hid::{HidTransport, REPORT_ID, REPORT_SIZE};

pub const CMD_WRITE_PROFILE: u8 = 0x04;
pub const CMD_WRITE_PER_KEY: u8 = 0x06;
pub const CMD_WRITE_COLORS: u8 = 0x0A;
pub const CMD_SYSPARAM: u8 = 0x0B;
pub const CMD_DISPLAY_CHUNK: u8 = 0x0C;
pub const CMD_DISPLAY_CTRL: u8 = 0x0D;

pub const CMD_READ_INFO: u8 = 0x82;
pub const CMD_READ_PROFILE: u8 = 0x84;
pub const CMD_READ_COLORS: u8 = 0x8A;

pub const INFO_LEN: usize = 10;
pub const PROFILE_LEN: usize = 128;
pub const COLORS_LEN: usize = 420; // 20 effects * 7 colors * 3 bytes
pub const PER_KEY_SLOTS: usize = 126;
pub const PER_KEY_LEN: usize = PER_KEY_SLOTS * 3; // 378 bytes planar (R[126], G[126], B[126])

pub const DISPLAY_WIDTH: usize = 320;
pub const DISPLAY_HEIGHT: usize = 172;
pub const DISPLAY_FRAME_BYTES: usize = DISPLAY_WIDTH * DISPLAY_HEIGHT * 2; // 110,080 bytes RGB565
pub const DISPLAY_CHUNK_SIZE: usize = 512;
pub const DISPLAY_CHUNKS_PER_FRAME: usize = DISPLAY_FRAME_BYTES.div_ceil(DISPLAY_CHUNK_SIZE); // 215
pub const DISPLAY_MAX_FRAMES: usize = 60; // MaxScreenFrame=60 in Dev/01BF/KB.ini

pub const DISPLAY_MODE_FINISH: u8 = 0;
pub const DISPLAY_MODE_START: u8 = 1;
pub const DISPLAY_MODE_ABORT: u8 = 2;

const ACK_TIMEOUT: Duration = Duration::from_secs(3);
const ACK_RETRIES: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EffectInfo {
    pub id: u8,
    pub name_de: &'static str,
    pub name_en: &'static str,
    /// Rainbow, Windmill, Waterfall ignore color selection and use built-in colors.
    pub fixed_color: bool,
    /// Off and Static have no animation speed.
    pub has_speed: bool,
}

pub const EFFECTS: &[EffectInfo] = &[
    EffectInfo { id: 0,  name_de: "Aus",              name_en: "Off",             fixed_color: true,  has_speed: false },
    EffectInfo { id: 1,  name_de: "Statisch",         name_en: "Static",          fixed_color: false, has_speed: false },
    EffectInfo { id: 2,  name_de: "Atmend",           name_en: "Breathing",       fixed_color: false, has_speed: true  },
    EffectInfo { id: 3,  name_de: "Regenbogen",       name_en: "Rainbow",         fixed_color: true,  has_speed: true  },
    EffectInfo { id: 4,  name_de: "Verblassen",       name_en: "Flash Away",      fixed_color: false, has_speed: true  },
    EffectInfo { id: 5,  name_de: "Regentropfen",     name_en: "Raindrops",       fixed_color: false, has_speed: true  },
    EffectInfo { id: 6,  name_de: "Regenbogenrad",    name_en: "Rainbow Wheel",   fixed_color: false, has_speed: true  },
    EffectInfo { id: 7,  name_de: "Welle (Ripple)",   name_en: "Ripple",          fixed_color: false, has_speed: true  },
    EffectInfo { id: 8,  name_de: "Funkelnde Sterne", name_en: "Twinkling Stars", fixed_color: false, has_speed: true  },
    EffectInfo { id: 9,  name_de: "Leuchtspur",       name_en: "Fading Trail",    fixed_color: false, has_speed: true  },
    EffectInfo { id: 10, name_de: "Schlange",         name_en: "Snake",           fixed_color: false, has_speed: true  },
    EffectInfo { id: 11, name_de: "Neon-Stream",      name_en: "Neon Stream",     fixed_color: false, has_speed: true  },
    EffectInfo { id: 12, name_de: "Reaktiv",          name_en: "Reactive",        fixed_color: false, has_speed: true  },
    EffectInfo { id: 13, name_de: "Sinuswelle",       name_en: "Sine Wave",       fixed_color: false, has_speed: true  },
    EffectInfo { id: 14, name_de: "Seitenscan",       name_en: "Side Scan",       fixed_color: false, has_speed: true  },
    EffectInfo { id: 15, name_de: "Windmühle",        name_en: "Windmill",        fixed_color: true,  has_speed: true  },
    EffectInfo { id: 16, name_de: "Wasserfall",       name_en: "Waterfall",       fixed_color: true,  has_speed: true  },
    EffectInfo { id: 17, name_de: "Blühend",          name_en: "Blossoming",      fixed_color: false, has_speed: true  },
];

pub fn effect_info(id: u8) -> Option<&'static EffectInfo> {
    EFFECTS.iter().find(|e| e.id == id)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaletteSwatch {
    pub index: u8,
    pub name_de: &'static str,
    pub rgb: [u8; 3],
    pub is_multicolor: bool,
}

pub const PALETTE_SWATCHES: &[PaletteSwatch] = &[
    PaletteSwatch { index: 0, name_de: "Rot",        rgb: [255, 40, 40],   is_multicolor: false },
    PaletteSwatch { index: 1, name_de: "Grün",       rgb: [40, 230, 80],   is_multicolor: false },
    PaletteSwatch { index: 2, name_de: "Blau",       rgb: [45, 130, 255],  is_multicolor: false },
    PaletteSwatch { index: 3, name_de: "Gelb",       rgb: [255, 225, 40],  is_multicolor: false },
    PaletteSwatch { index: 4, name_de: "Pink",       rgb: [255, 50, 210],  is_multicolor: false },
    PaletteSwatch { index: 5, name_de: "Cyan",       rgb: [30, 235, 245],  is_multicolor: false },
    PaletteSwatch { index: 6, name_de: "Weiß",       rgb: [245, 248, 255], is_multicolor: false },
    PaletteSwatch { index: 7, name_de: "Regenbogen", rgb: [255, 120, 200], is_multicolor: true  },
];

/// Default 420-byte color table (20 effects × 7 standard RGB palette entries).
pub fn default_color_table() -> [u8; COLORS_LEN] {
    const BASE: [u8; 21] = [
        255, 0, 0, // 0 Red
        0, 255, 0, // 1 Green
        0, 0, 255, // 2 Blue
        255, 255, 0, // 3 Yellow
        255, 0, 255, // 4 Pink
        0, 255, 255, // 5 Cyan
        255, 255, 255, // 6 White
    ];
    let mut table = [0u8; COLORS_LEN];
    for slot in 0..20 {
        table[slot * 21..slot * 21 + 21].copy_from_slice(&BASE);
    }
    table
}

#[derive(Debug, Clone)]
pub struct FirmwareInfo {
    pub psd: [u8; 6],
    pub version_hex: String,
}

impl FirmwareInfo {
    pub fn psd_hex(&self) -> String {
        self.psd
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LightingState {
    pub effect: u8,
    pub brightness: u8,     // 0..=20
    pub speed: u8,          // 0..=4
    pub palette_index: u8,  // 0..=7 (0..=6 solid palette, 7 multicolor)
    pub custom_rgb: [u8; 3],
    pub use_custom_rgb: bool,
    pub per_key_mode: bool, // profile[9] == 1
}

impl Default for LightingState {
    fn default() -> Self {
        Self {
            effect: 1,
            brightness: 20,
            speed: 2,
            palette_index: 7,
            custom_rgb: [0, 180, 255],
            use_custom_rgb: false,
            per_key_mode: false,
        }
    }
}

/// Build a standard 520-byte Report `0x09` packet.
pub fn build_packet(command: u8, flag: u8, board: u8, length: u16, payload: &[u8]) -> [u8; REPORT_SIZE] {
    let mut buf = [0u8; REPORT_SIZE];
    buf[0] = REPORT_ID;
    buf[1] = command;
    buf[2] = flag;
    buf[3] = board;
    buf[4] = 1; // packet count
    buf[5] = 0; // packet index
    let [lo, hi] = length.to_le_bytes();
    buf[6] = lo;
    buf[7] = hi;
    let copy_len = payload.len().min(REPORT_SIZE - 8);
    buf[8..8 + copy_len].copy_from_slice(&payload[..copy_len]);
    buf
}

#[derive(Debug)]
pub enum ResponseError {
    Rejected { command: u8, status: u8 },
    Malformed(String),
}

impl std::fmt::Display for ResponseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ResponseError::Rejected { command, status } => {
                write!(f, "Firmware lehnte Befehl 0x{command:02X} ab (Status 0x{status:02X})")
            }
            ResponseError::Malformed(msg) => write!(f, "{msg}"),
        }
    }
}

pub fn parse_response<'a>(
    resp: &'a [u8; REPORT_SIZE],
    command: u8,
    expected_len: usize,
    board: u8,
) -> Result<&'a [u8], ResponseError> {
    if resp[0] == REPORT_ID
        && resp[1] == (command & 0x7F)
        && resp[2] != 0
        && resp[6] == 0
        && resp[7] == 0
    {
        return Err(ResponseError::Rejected {
            command,
            status: resp[2],
        });
    }
    if resp[0] != REPORT_ID || resp[1] != command {
        return Err(ResponseError::Malformed(format!(
            "Unerwartete Antwort auf 0x{command:02X}: {:02X?}",
            &resp[..8]
        )));
    }
    if resp[2] != 0 || resp[3] != board || resp[4] != 1 || resp[5] != 0 {
        return Err(ResponseError::Malformed(format!(
            "Unerwarteter Antwort-Header auf 0x{command:02X}: {:02X?}",
            &resp[..8]
        )));
    }
    let got_len = u16::from_le_bytes([resp[6], resp[7]]) as usize;
    if got_len != expected_len || 8 + got_len > REPORT_SIZE {
        return Err(ResponseError::Malformed(format!(
            "Unerwartete Payload-Länge für 0x{command:02X}: erwartet {expected_len}, erhalten {got_len}"
        )));
    }
    Ok(&resp[8..8 + got_len])
}

/// Build the `0x82` read-only firmware/device info packet.
pub fn build_info_packet() -> [u8; REPORT_SIZE] {
    build_packet(CMD_READ_INFO, 1, 0, INFO_LEN as u16, &[])
}

pub fn parse_info_response(resp: &[u8; REPORT_SIZE]) -> Result<FirmwareInfo, String> {
    if resp[0] != REPORT_ID || resp[1] != CMD_READ_INFO || resp[4] != 1 || resp[5] != 0 {
        return Err(format!("Unerwartete Info-Antwort: {:02X?}", &resp[..18]));
    }
    let got_len = u16::from_le_bytes([resp[6], resp[7]]) as usize;
    if got_len != INFO_LEN {
        return Err(format!("Unerwartete Info-Länge: {got_len}"));
    }
    let mut psd = [0u8; 6];
    psd.copy_from_slice(&resp[8..14]);
    let version_hex = format!("{:02X}{:02X}", resp[16], resp[17]);
    Ok(FirmwareInfo { psd, version_hex })
}

/// Decode lighting parameters from a 128-byte hardware profile (plus optional 420-byte color table).
pub fn decode_lighting(profile: &[u8; PROFILE_LEN], colors: Option<&[u8; COLORS_LEN]>) -> Result<LightingState, String> {
    let per_key_mode = profile[9] == 1;
    let raw_effect = profile[10];
    if profile[5] > 1 {
        return Err(format!("Unbekanntes Profilformat: {}", profile[5]));
    }
    if per_key_mode {
        let bri = if profile[5] == 0 {
            let slot = (raw_effect as usize).clamp(1, 19);
            profile[56 + slot * 2].min(20)
        } else {
            profile[6].min(20)
        };
        return Ok(LightingState {
            effect: 1, // Static fallback if user switches back to built-in effects
            brightness: bri,
            speed: 2,
            palette_index: 0,
            custom_rgb: [0, 180, 255],
            use_custom_rgb: false,
            per_key_mode: true,
        });
    }
    let effect = raw_effect;
    if effect_info(effect).is_none() {
        return Err(format!("Unbekannter Lichteffekt {effect}"));
    }
    if effect == 0 {
        return Ok(LightingState {
            effect: 0,
            brightness: 0,
            speed: 0,
            palette_index: 0,
            custom_rgb: [255, 255, 255],
            use_custom_rgb: false,
            per_key_mode: false,
        });
    }

    let (brightness, speed, palette_index) = if profile[5] == 0 {
        let off = 56 + (effect as usize) * 2;
        let bri = profile[off].min(20);
        let packed = profile[off + 1];
        (bri, (packed >> 4).min(4), packed & 0x0F)
    } else {
        (profile[6].min(20), profile[7].min(4), profile[8] & 0x0F)
    };

    let custom_rgb = if let Some(tbl) = colors {
        let off = (effect as usize) * 21;
        [tbl[off], tbl[off + 1], tbl[off + 2]]
    } else if palette_index < 7 {
        PALETTE_SWATCHES[palette_index as usize].rgb
    } else {
        [0, 180, 255]
    };

    Ok(LightingState {
        effect,
        brightness,
        speed,
        palette_index: palette_index.min(7),
        custom_rgb,
        use_custom_rgb: false,
        per_key_mode: false,
    })
}

/// Apply desired lighting settings onto an existing 128-byte hardware profile and 420-byte color table.
pub fn encode_lighting(
    original_profile: &[u8; PROFILE_LEN],
    color_table: &[u8; COLORS_LEN],
    state: &LightingState,
) -> Result<([u8; PROFILE_LEN], [u8; COLORS_LEN], bool), String> {
    let info = effect_info(state.effect)
        .ok_or_else(|| format!("Nicht unterstützter Effekt {}", state.effect))?;
    let mut profile = *original_profile;
    let mut colors = *color_table;
    let mut write_color_table = false;

    if state.per_key_mode {
        profile[9] = 1;
        profile[11] = 0x20; // custom per-key group 0
        // Set brightness for custom mode (stored in current effect slot / global)
        let eff = if state.effect == 0 { 1 } else { state.effect };
        profile[10] = eff;
        if profile[5] == 0 {
            let off = 56 + (eff as usize) * 2;
            profile[off] = state.brightness.min(20);
        } else {
            profile[6] = state.brightness.min(20);
        }
        return Ok((profile, colors, false));
    }

    profile[9] = 0; // Built-in effect mode
    profile[10] = state.effect;

    if state.effect == 0 {
        return Ok((profile, colors, false));
    }

    let bri = state.brightness.min(20);
    let spd = state.speed.min(4);

    let pal = if info.fixed_color {
        // Preserve stored palette nibble for fixed-color effects (Rainbow, Windmill, Waterfall)
        if profile[5] == 0 {
            profile[57 + (state.effect as usize) * 2] & 0x0F
        } else {
            profile[8] & 0x0F
        }
    } else if state.use_custom_rgb {
        let off = (state.effect as usize) * 21;
        colors[off] = state.custom_rgb[0];
        colors[off + 1] = state.custom_rgb[1];
        colors[off + 2] = state.custom_rgb[2];
        write_color_table = true;
        0 // Slot 0 holds the custom RGB triple
    } else {
        state.palette_index.min(7)
    };

    if profile[5] == 0 {
        let off = 56 + (state.effect as usize) * 2;
        profile[off] = bri;
        profile[off + 1] = (spd << 4) | (pal & 0x0F);
    } else {
        profile[6] = bri;
        profile[7] = spd;
        profile[8] = pal & 0x0F;
    }

    Ok((profile, colors, write_color_table))
}

/// Build a 378-byte planar RGB payload for Command `0x06` (per-key custom lighting).
/// Plane 0 = R[0..126], Plane 1 = G[0..126], Plane 2 = B[0..126].
pub fn build_per_key_packet(group: u8, per_key_rgb: &[[u8; 3]; PER_KEY_SLOTS]) -> [u8; REPORT_SIZE] {
    let mut payload = [0u8; PER_KEY_LEN];
    for (idx, rgb) in per_key_rgb.iter().enumerate() {
        payload[idx] = rgb[0];
        payload[PER_KEY_SLOTS + idx] = rgb[1];
        payload[PER_KEY_SLOTS * 2 + idx] = rgb[2];
    }
    build_packet(CMD_WRITE_PER_KEY, 0, group, PER_KEY_LEN as u16, &payload)
}

/// Build the 14-byte `0x0B` SysParam packet syncing both desktop volume (0..=100) and local clock.
pub fn build_sysparam_packet(volume: u8, now: &DateTime<Local>) -> [u8; REPORT_SIZE] {
    let year = now.year() as u16;
    let [y_lo, y_hi] = year.to_le_bytes();
    let dow = now.weekday().num_days_from_sunday() as u8; // Sun=0 .. Sat=6

    let payload: [u8; 14] = [
        volume.min(100),
        0, // CPU unused on RK-S98
        0, // RAM unused on RK-S98
        y_lo,
        y_hi,
        now.month() as u8,
        now.day() as u8,
        now.hour() as u8,
        now.minute() as u8,
        now.second() as u8,
        dow,
        0,
        0,
        0,
    ];
    build_packet(CMD_SYSPARAM, 0, 0, payload.len() as u16, &payload)
}

/// Build a `0x0D` TFT display upload control packet (Start=1, Finish=0, Abort=2).
pub fn build_display_control_packet(mode: u8, frame_count: u8, delay_ms: u16) -> [u8; REPORT_SIZE] {
    let mut payload = [0u8; 5];
    payload[0] = mode << 6;
    payload[1] = frame_count;
    let [d_lo, d_hi] = delay_ms.to_le_bytes();
    payload[3] = d_lo;
    payload[4] = d_hi;
    build_packet(CMD_DISPLAY_CTRL, 0, 0, 5, &payload)
}

/// Build a `0x0C` TFT display chunk packet carrying up to 512 bytes of big-endian RGB565 data.
pub fn build_display_chunk_packet(
    frame_index: u8,
    chunk_index: u8,
    chunk: &[u8],
) -> [u8; REPORT_SIZE] {
    let mut buf = [0u8; REPORT_SIZE];
    let len = chunk.len().min(DISPLAY_CHUNK_SIZE);
    let checksum: u8 = chunk[..len].iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
    let [l_lo, l_hi] = (len as u16).to_le_bytes();
    buf[0] = REPORT_ID;
    buf[1] = CMD_DISPLAY_CHUNK;
    buf[2] = 0;
    buf[3] = frame_index;
    buf[4] = chunk_index;
    buf[5] = checksum;
    buf[6] = l_lo;
    buf[7] = l_hi;
    buf[8..8 + len].copy_from_slice(&chunk[..len]);
    buf
}

/// Classify an input report received during display upload.
/// Returns `Some(true)` for ACK, `Some(false)` for NAK, `None` for unrelated input.
pub fn parse_display_ack(report: &[u8]) -> Option<bool> {
    if report.len() >= 4 && report[0] == REPORT_ID && report[2] == 6 {
        Some(report[3] == 1)
    } else {
        None
    }
}

/// High-level controller wrapping a `HidTransport`.
pub struct KeyboardController {
    pub transport: HidTransport,
    colors_readable: std::cell::Cell<Option<bool>>,
}

#[derive(Debug, Clone)]
pub struct UploadProgress {
    pub frame: usize,
    pub total_frames: usize,
    pub chunk: usize,
    pub total_chunks: usize,
}

impl KeyboardController {
    pub fn new(transport: HidTransport) -> Self {
        Self {
            transport,
            colors_readable: std::cell::Cell::new(None),
        }
    }

    pub fn read_info(&self) -> Result<FirmwareInfo, String> {
        let resp = self.transport.exchange(&build_info_packet())?;
        parse_info_response(&resp)
    }

    pub fn read_profile(&self, board: u8) -> Result<[u8; PROFILE_LEN], String> {
        let req = build_packet(CMD_READ_PROFILE, 0, board, PROFILE_LEN as u16, &[]);
        let resp = self.transport.exchange(&req)?;
        let payload = parse_response(&resp, CMD_READ_PROFILE, PROFILE_LEN, board)
            .map_err(|e| e.to_string())?;
        let mut out = [0u8; PROFILE_LEN];
        out.copy_from_slice(payload);
        Ok(out)
    }

    /// Try to read the 420-byte effect color table (`0x8A`).
    /// Returns `Ok(None)` if the firmware rejects `0x8A` with status `0x06` (normal on RK-S98),
    /// and caches that fact so subsequent operations don't stall EP0 by repeating `0x8A`.
    pub fn try_read_colors(&self, board: u8) -> Result<Option<[u8; COLORS_LEN]>, String> {
        if self.colors_readable.get() == Some(false) {
            return Ok(None);
        }
        let req = build_packet(CMD_READ_COLORS, 0, board, COLORS_LEN as u16, &[]);
        let resp = self.transport.exchange(&req)?;
        match parse_response(&resp, CMD_READ_COLORS, COLORS_LEN, board) {
            Ok(payload) => {
                self.colors_readable.set(Some(true));
                let mut out = [0u8; COLORS_LEN];
                out.copy_from_slice(payload);
                Ok(Some(out))
            }
            Err(ResponseError::Rejected { status: 6, .. }) => {
                self.colors_readable.set(Some(false));
                thread::sleep(Duration::from_millis(80));
                Ok(None)
            }
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn read_lighting(
        &self,
        board: u8,
        cached_colors: Option<&[u8; COLORS_LEN]>,
    ) -> Result<(LightingState, [u8; PROFILE_LEN], Option<[u8; COLORS_LEN]>), String> {
        let profile = self.read_profile(board)?;
        let hw_colors = self.try_read_colors(board)?;
        let effective_colors = hw_colors.as_ref().or(cached_colors);
        let state = decode_lighting(&profile, effective_colors)?;
        Ok((state, profile, hw_colors))
    }

    /// Write lighting mode/brightness/speed/palette (and custom RGB color table when requested)
    /// to hardware profile `board` (0..=2) with readback verification.
    pub fn apply_lighting(
        &self,
        board: u8,
        desired: &LightingState,
        cached_colors: &[u8; COLORS_LEN],
    ) -> Result<([u8; PROFILE_LEN], [u8; COLORS_LEN]), String> {
        let orig_profile = self.read_profile(board)?;
        let hw_colors = self.try_read_colors(board)?;
        let base_colors = hw_colors.as_ref().unwrap_or(cached_colors);

        let (new_profile, new_colors, write_colors) =
            encode_lighting(&orig_profile, base_colors, desired)?;

        if write_colors {
            let pkt = build_packet(CMD_WRITE_COLORS, 0, board, COLORS_LEN as u16, &new_colors);
            self.transport.send_feature(&pkt)?;
            thread::sleep(Duration::from_millis(160));
            if hw_colors.is_some() {
                if let Some(verify) = self.try_read_colors(board)? {
                    if verify != new_colors {
                        return Err("Farbtabellen-Verifikation nach dem Schreiben fehlgeschlagen.".into());
                    }
                }
            }
        }

        if new_profile != orig_profile || write_colors {
            let pkt = build_packet(CMD_WRITE_PROFILE, 0, board, PROFILE_LEN as u16, &new_profile);
            self.transport.send_feature(&pkt)?;
            thread::sleep(Duration::from_millis(140));
        }

        let verified = self.read_profile(board)?;
        if verified != new_profile {
            return Err("Profil-Verifikation nach dem Schreiben weicht ab.".into());
        }

        Ok((verified, new_colors))
    }

    /// Upload a per-key custom RGB map (Command `0x06`) and switch the profile to per-key mode.
    pub fn apply_per_key(
        &self,
        board: u8,
        brightness: u8,
        per_key_rgb: &[[u8; 3]; PER_KEY_SLOTS],
    ) -> Result<[u8; PROFILE_LEN], String> {
        let orig_profile = self.read_profile(board)?;

        // 1. Send planar 378-byte RGB data to group 0 (Command 0x06)
        let led_pkt = build_per_key_packet(0, per_key_rgb);
        self.transport.send_feature(&led_pkt)?;
        thread::sleep(Duration::from_millis(160));

        // 2. Activate per-key custom mode in profile:
        //    profile[9] = 1 (custom/Gaoshou per-key mode)
        //    profile[10] = 19 (0x13, hardware-canonical custom mode ID observed on 01BF)
        //    profile[11] = 0x20 (custom group 0)
        let bri = brightness.min(20);
        let mut new_profile = orig_profile;
        new_profile[9] = 1;
        new_profile[10] = 19;
        new_profile[11] = 0x20;
        if new_profile[5] == 0 {
            new_profile[56 + 19 * 2] = bri;
        }
        new_profile[6] = bri;

        let pkt = build_packet(CMD_WRITE_PROFILE, 0, board, PROFILE_LEN as u16, &new_profile);
        self.transport.send_feature(&pkt)?;
        thread::sleep(Duration::from_millis(160));

        let verified = self.read_profile(board)?;
        if verified[9] != 1 || verified[11] != 0x20 {
            return Err("Profil-Verifikation nach Einzel-Tasten-Upload weicht ab.".into());
        }
        Ok(verified)
    }

    /// Sync local system clock and desktop volume (0..=100%) to the keyboard TFT display.
    pub fn sync_clock_and_volume(&self, volume: u8) -> Result<DateTime<Local>, String> {
        let now = Local::now();
        let pkt = build_sysparam_packet(volume, &now);
        self.transport.send_feature(&pkt)?;
        Ok(now)
    }

    fn wait_for_ack(&mut self, timeout: Duration) -> Result<Option<bool>, String> {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let ms = remaining.as_millis().clamp(1, 250) as i32;
            if let Some(report) = self.transport.read_input(ms)? {
                if let Some(ack) = parse_display_ack(&report) {
                    return Ok(Some(ack));
                }
            }
        }
        Ok(None)
    }

    fn send_acked(&mut self, pkt: &[u8; REPORT_SIZE]) -> Result<(), String> {
        for _attempt in 0..=ACK_RETRIES {
            self.transport.send_feature(pkt)?;
            match self.wait_for_ack(ACK_TIMEOUT)? {
                Some(true) => return Ok(()),
                Some(false) => continue, // NAK -> retry
                None => {
                    return Err(
                        "Tastatur antwortet nicht mehr auf Bild-Upload (Timeout nach 3s).".into(),
                    );
                }
            }
        }
        Err("Tastatur hat ein Bilddaten-Paket wiederholt abgelehnt (NAK).".into())
    }

    /// Upload 1..=60 RGB565 frames (each 110,080 bytes) to the keyboard's 320x172 TFT display.
    pub fn upload_display<F>(
        &mut self,
        frames: &[Vec<u8>],
        delay_ms: u16,
        cancel: &AtomicBool,
        mut on_progress: F,
    ) -> Result<usize, String>
    where
        F: FnMut(UploadProgress),
    {
        if frames.is_empty() || frames.len() > DISPLAY_MAX_FRAMES {
            return Err(format!(
                "Frame-Anzahl muss zwischen 1 und {DISPLAY_MAX_FRAMES} liegen (erhalten: {}).",
                frames.len()
            ));
        }
        for (idx, f) in frames.iter().enumerate() {
            if f.len() != DISPLAY_FRAME_BYTES {
                return Err(format!(
                    "Frame {idx} hat {} Bytes statt {DISPLAY_FRAME_BYTES} Bytes.",
                    f.len()
                ));
            }
        }

        // Official software subtracts 25 ms per-frame firmware overhead when >= 25 ms.
        let wire_delay = if frames.len() > 1 && delay_ms >= 25 {
            delay_ms - 25
        } else if frames.len() > 1 {
            delay_ms
        } else {
            0
        };

        self.transport.drain_inputs();

        let total_frames = frames.len();
        let total_chunks = total_frames * DISPLAY_CHUNKS_PER_FRAME;
        let mut done_chunks = 0usize;

        let upload_res: Result<(), String> = (|| {
            if cancel.load(Ordering::Relaxed) {
                return Err("Upload abgebrochen.".into());
            }
            let start_pkt =
                build_display_control_packet(DISPLAY_MODE_START, total_frames as u8, wire_delay);
            self.send_acked(&start_pkt)?;

            for (frame_idx, frame) in frames.iter().enumerate() {
                for chunk_idx in 0..DISPLAY_CHUNKS_PER_FRAME {
                    if cancel.load(Ordering::Relaxed) {
                        return Err("Upload vom Benutzer abgebrochen.".into());
                    }
                    let start = chunk_idx * DISPLAY_CHUNK_SIZE;
                    let end = (start + DISPLAY_CHUNK_SIZE).min(frame.len());
                    let pkt = build_display_chunk_packet(
                        frame_idx as u8,
                        chunk_idx as u8,
                        &frame[start..end],
                    );
                    self.send_acked(&pkt)?;
                    done_chunks += 1;
                    on_progress(UploadProgress {
                        frame: frame_idx + 1,
                        total_frames,
                        chunk: done_chunks,
                        total_chunks,
                    });
                }
            }

            if cancel.load(Ordering::Relaxed) {
                return Err("Upload vom Benutzer abgebrochen.".into());
            }

            let finish_pkt =
                build_display_control_packet(DISPLAY_MODE_FINISH, total_frames as u8, wire_delay);
            self.transport.send_feature(&finish_pkt)?;
            let _ = self.wait_for_ack(Duration::from_millis(500));
            Ok(())
        })();

        if let Err(err) = upload_res {
            let abort_pkt = build_display_control_packet(DISPLAY_MODE_ABORT, 0, 0);
            let _ = self.transport.send_feature(&abort_pkt);
            return Err(err);
        }

        Ok(total_frames)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn clock_and_volume_packet_matches_wire_spec() {
        let dt = Local.with_ymd_and_hms(2026, 3, 10, 14, 30, 45).unwrap();
        let pkt = build_sysparam_packet(65, &dt);
        assert_eq!(&pkt[0..8], &[0x09, 0x0B, 0x00, 0x00, 0x01, 0x00, 0x0E, 0x00]);
        assert_eq!(
            &pkt[8..22],
            &[0x41, 0x00, 0x00, 0xEA, 0x07, 0x03, 0x0A, 0x0E, 0x1E, 0x2D, 0x02, 0, 0, 0]
        );
    }

    #[test]
    fn decode_and_encode_live_profile_roundtrip() {
        let mut profile = [0u8; PROFILE_LEN];
        profile[5] = 0;
        profile[9] = 0;
        profile[10] = 7; // Ripple
        profile[56] = 0xFF;
        profile[57] = 0xFF;
        profile[56 + 7 * 2] = 20; // brightness 20
        profile[57 + 7 * 2] = (3 << 4) | 7; // speed 3, multicolor

        let st = decode_lighting(&profile, None).unwrap();
        assert_eq!(st.effect, 7);
        assert_eq!(st.brightness, 20);
        assert_eq!(st.speed, 3);
        assert_eq!(st.palette_index, 7);
        assert!(!st.per_key_mode);

        let colors = default_color_table();
        let mut desired = st;
        desired.effect = 1; // Static
        desired.brightness = 16;
        desired.use_custom_rgb = true;
        desired.custom_rgb = [10, 200, 255];

        let (p2, c2, wrote_colors) = encode_lighting(&profile, &colors, &desired).unwrap();
        assert!(wrote_colors);
        assert_eq!(p2[9], 0);
        assert_eq!(p2[10], 1);
        assert_eq!(p2[58], 16);
        assert_eq!(p2[59] & 0x0F, 0);
        assert_eq!(&c2[21..24], &[10, 200, 255]);
    }

    #[test]
    fn display_chunk_checksum_and_header() {
        let data = vec![0xAAu8; 512];
        let pkt = build_display_chunk_packet(2, 15, &data);
        assert_eq!(pkt[0], 0x09);
        assert_eq!(pkt[1], 0x0C);
        assert_eq!(pkt[3], 2);
        assert_eq!(pkt[4], 15);
        assert_eq!(pkt[5], (512u32 * 0xAA) as u8);
        assert_eq!(u16::from_le_bytes([pkt[6], pkt[7]]), 512);
        assert_eq!(&pkt[8..520], &data[..]);
    }
}
