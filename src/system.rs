//! Linux system integration: PipeWire/PulseAudio volume reading & local state persistence.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::protocol::{default_color_table, COLORS_LEN, PER_KEY_SLOTS};

/// Read current Linux default audio sink volume as a percentage (0..=100).
/// Tries `wpctl` (PipeWire/WirePlumber) first, then falls back to `pactl` (PulseAudio).
pub fn read_system_volume() -> Option<u8> {
    if let Some(v) = read_wpctl_volume() {
        return Some(v);
    }
    read_pactl_volume()
}

fn read_wpctl_volume() -> Option<u8> {
    let out = Command::new("wpctl")
        .args(["get-volume", "@DEFAULT_AUDIO_SINK@"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    if text.contains("[MUTED]") {
        return Some(0);
    }
    // Format: "Volume: 0.64"
    let val_str = text.split_whitespace().nth(1)?;
    let vol: f32 = val_str.parse().ok()?;
    Some((vol * 100.0).round().clamp(0.0, 100.0) as u8)
}

fn read_pactl_volume() -> Option<u8> {
    let out = Command::new("pactl")
        .args(["get-sink-volume", "@DEFAULT_SINK@"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    for token in text.split_whitespace() {
        if let Some(num) = token.strip_suffix('%') {
            if let Ok(pct) = num.parse::<u16>() {
                return Some(pct.min(100) as u8);
            }
        }
    }
    None
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NamedPerKeyProfile {
    pub name: String,
    pub colors: Vec<[u8; 3]>,
    pub brightness: u8,
}

fn default_saved_profiles() -> Vec<NamedPerKeyProfile> {
    vec![
        NamedPerKeyProfile {
            name: "Blade Runner (1982)".into(),
            colors: crate::presets::blade_runner_1982().to_vec(),
            brightness: 20,
        },
        NamedPerKeyProfile {
            name: "Gaming (WASD + Pfeile)".into(),
            colors: crate::presets::gaming_wasd().to_vec(),
            brightness: 20,
        },
        NamedPerKeyProfile {
            name: "Regenbogen-Verlauf".into(),
            colors: crate::presets::static_rainbow().to_vec(),
            brightness: 20,
        },
    ]
}

/// Persistent local state stored in `~/.config/rk-studio/state.json`.
///
/// Necessary because the RK-S98 firmware rejects `0x8A` color-table readback (status 0x06),
/// so we remember the user's last written 420-byte color table and per-key color map.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedState {
    pub color_tables: [Vec<u8>; 3],
    pub per_key_rgb: Vec<[u8; 3]>,
    #[serde(default = "default_saved_profiles")]
    pub saved_profiles: Vec<NamedPerKeyProfile>,
    pub auto_sync_clock: bool,
    pub sync_volume_with_clock: bool,
    pub german_legends: bool,
}

impl Default for SavedState {
    fn default() -> Self {
        let def = default_color_table().to_vec();
        Self {
            color_tables: [def.clone(), def.clone(), def],
            per_key_rgb: crate::presets::blade_runner_1982().to_vec(),
            saved_profiles: default_saved_profiles(),
            auto_sync_clock: true,
            sync_volume_with_clock: true,
            german_legends: true,
        }
    }
}

impl SavedState {
    fn config_path() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
        Some(base.join("rk-studio").join("state.json"))
    }

    pub fn load() -> Self {
        let Some(path) = Self::config_path() else {
            return Self::default();
        };
        let Ok(raw) = fs::read_to_string(&path) else {
            return Self::default();
        };
        let mut state: Self = serde_json::from_str(&raw).unwrap_or_default();
        for tbl in &mut state.color_tables {
            if tbl.len() != COLORS_LEN {
                *tbl = default_color_table().to_vec();
            }
        }
        if state.per_key_rgb.len() != PER_KEY_SLOTS {
            state.per_key_rgb.resize(PER_KEY_SLOTS, [0, 180, 255]);
        }
        if state.saved_profiles.is_empty() {
            state.saved_profiles = default_saved_profiles();
        }
        for p in &mut state.saved_profiles {
            if p.colors.len() != PER_KEY_SLOTS {
                p.colors.resize(PER_KEY_SLOTS, [0, 0, 0]);
            }
        }
        state
    }

    pub fn save(&self) {
        let Some(path) = Self::config_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = fs::write(path, json);
        }
    }

    pub fn color_table_for(&self, board: u8) -> [u8; COLORS_LEN] {
        let idx = (board as usize).min(2);
        let mut out = default_color_table();
        if self.color_tables[idx].len() == COLORS_LEN {
            out.copy_from_slice(&self.color_tables[idx]);
        }
        out
    }

    pub fn set_color_table_for(&mut self, board: u8, table: &[u8; COLORS_LEN]) {
        let idx = (board as usize).min(2);
        self.color_tables[idx] = table.to_vec();
    }

    pub fn per_key_array(&self) -> [[u8; 3]; PER_KEY_SLOTS] {
        let mut arr = [[0u8; 3]; PER_KEY_SLOTS];
        for (i, c) in self.per_key_rgb.iter().take(PER_KEY_SLOTS).enumerate() {
            arr[i] = *c;
        }
        arr
    }
}
