//! Curated static per-key RGB lighting presets for the RK-S98RGB ISO (`258a:01bf`).

use crate::layout::{BOARD_WIDTH, KEYS};
use crate::protocol::PER_KEY_SLOTS;

/// Classic **Blade Runner (1982)** static cyberpunk palette (Los Angeles 2019):
/// - Deep midnight rain blue & electric cyan on the left (Spinner HUD / neon rain)
/// - Smooth transition through noir indigo & neon violet in the center
/// - Chinatown neon magenta / hot pink across the right alphanumeric keys & arrows
/// - Warm Tyrell / Voight-Kampff amber-gold highlights on Esc, Backspace, ISO Enter & Numpad digits
pub fn blade_runner_1982() -> [[u8; 3]; PER_KEY_SLOTS] {
    let mut rgb = [[0u8; 3]; PER_KEY_SLOTS];

    const TYRELL_ALERT: [u8; 3] = [255, 55, 10]; // Esc: Voight-Kampff / Spinner alert crimson-amber
    const TYRELL_AMBER: [u8; 3] = [255, 140, 0]; // ISO Enter, Backspace, Del, Numpad digits: warm 1982 amber-gold
    const SPINNER_CYAN: [u8; 3] = [0, 230, 255]; // Spacebar, WASD, Nav, Numpad ops: electric rain cyan
    const RAIN_BLUE: [u8; 3] = [14, 72, 240]; // Left modifiers: deep nocturnal midnight blue
    const NOIR_VIOLET: [u8; 3] = [165, 20, 235]; // Right modifiers: electric violet-magenta
    const CHINATOWN_PINK: [u8; 3] = [255, 18, 128]; // Arrow keys & NumEnter: iconic 1982 neon magenta

    // Smooth 1982 Blade Runner horizontal neon field:
    // Rain Cyan -> Midnight Cyan-Blue -> Neon Violet -> Chinatown Magenta
    let neon_field = |x_center: f32, y_center: f32| -> [u8; 3] {
        // Normalize across main block x=[22..691]
        let t = ((x_center - 22.0) / 640.0).clamp(0.0, 1.0);
        let row_tint = ((y_center - 24.0) / 270.0).clamp(0.0, 1.0);

        let stops: &[(f32, [f32; 3])] = &[
            (0.00, [0.0, 180.0, 255.0]),   // Rainy electric cyan-blue
            (0.28, [0.0, 235.0, 255.0]),   // Bright neon cyan reflection
            (0.55, [115.0, 35.0, 255.0]),  // Midnight cyberpunk indigo-violet
            (0.80, [235.0, 20.0, 195.0]),  // Neon orchid-magenta
            (1.00, [255, 16, 115].map(|v| v as f32)), // Chinatown hot magenta
        ];

        let mut c = stops[0].1;
        for w in stops.windows(2) {
            let (t0, c0) = w[0];
            let (t1, c1) = w[1];
            if t >= t0 && t <= t1 {
                let u = (t - t0) / (t1 - t0);
                c = [
                    c0[0] + (c1[0] - c0[0]) * u,
                    c0[1] + (c1[1] - c0[1]) * u,
                    c0[2] + (c1[2] - c0[2]) * u,
                ];
                break;
            }
        }

        // Subtle atmospheric depth: upper function row slightly cooler/darker rain sky
        let dim = 0.85 + 0.15 * row_tint;
        [
            (c[0] * dim).round().clamp(0.0, 255.0) as u8,
            (c[1] * dim).round().clamp(0.0, 255.0) as u8,
            (c[2] * dim).round().clamp(0.0, 255.0) as u8,
        ]
    };

    // Pass 1: Paint every key with the atmospheric cyan -> violet -> magenta skyline field
    for key in KEYS {
        if key.led_index >= PER_KEY_SLOTS {
            continue;
        }
        let cx = (key.x1 + key.x2) * 0.5;
        let cy = (key.y1 + key.y2) * 0.5;
        rgb[key.led_index] = neon_field(cx, cy);
    }

    // Pass 2: Iconic 1982 Blade Runner zone accents
    // Left modifiers: deep nocturnal rain blue
    for &idx in &[2usize, 3, 4, 5, 11, 17] {
        // Tab, Caps, LShift, LCtrl, LWin, LAlt
        rgb[idx] = RAIN_BLUE;
    }

    // Right modifiers: deep neon violet-magenta
    for &idx in &[53usize, 59, 65, 82] {
        // AltGr, FN, RCtrl, RShift
        rgb[idx] = NOIR_VIOLET;
    }

    // Spacebar: glowing Spinner HUD cyan bar
    rgb[35] = SPINNER_CYAN;

    // WASD subtle bright cyan highlight
    for &idx in &[14usize, 9, 15, 21] {
        rgb[idx] = [0, 255, 240];
    }

    // Esc: fiery Tyrell / Voight-Kampff crimson-amber
    rgb[0] = TYRELL_ALERT;

    // Warm 1982 Tyrell Amber-Gold key landmarks: ISO Enter, Backspace, Delete
    rgb[81] = TYRELL_AMBER; // ISO Enter
    rgb[79] = [255, 115, 0]; // Backspace
    rgb[84] = TYRELL_AMBER; // Entf / Delete

    // Nav column (Home/Pos1, PgUp, PgDn): crisp electric cyan
    for &idx in &[85usize, 86, 87] {
        rgb[idx] = SPINNER_CYAN;
    }

    // Arrow cluster: hot Chinatown neon magenta
    for &idx in &[88usize, 83, 89, 95] {
        rgb[idx] = CHINATOWN_PINK;
    }

    // Numpad: Voight-Kampff / Esper CRT Console
    // Digits 0-9 & decimal: warm CRT amber-gold
    for &idx in &[
        92usize, 98, 104, // 7, 8, 9
        93, 99, 105, // 4, 5, 6
        94, 100, 106, // 1, 2, 3
        101, 107, // 0, ,
    ] {
        rgb[idx] = TYRELL_AMBER;
    }
    // Numpad operators (NumLock, /, *, -, +): Esper terminal cyan
    for &idx in &[91usize, 97, 103, 109, 110] {
        rgb[idx] = [0, 200, 255];
    }
    // Numpad Enter: Chinatown neon magenta
    rgb[112] = CHINATOWN_PINK;

    rgb
}

/// Gaming preset: deep nocturnal blue base with red WASD, cyan arrows, amber Esc.
pub fn gaming_wasd() -> [[u8; 3]; PER_KEY_SLOTS] {
    let mut rgb = [[18, 26, 48]; PER_KEY_SLOTS];
    for &idx in &[14usize, 9, 15, 21] {
        rgb[idx] = [255, 50, 70];
    }
    for &idx in &[88usize, 83, 89, 95] {
        rgb[idx] = [40, 220, 255];
    }
    rgb[0] = [255, 190, 30];
    rgb
}

/// Static horizontal rainbow sweep across the entire board.
pub fn static_rainbow() -> [[u8; 3]; PER_KEY_SLOTS] {
    let mut rgb = [[0u8; 3]; PER_KEY_SLOTS];
    for key in KEYS {
        if key.led_index < PER_KEY_SLOTS {
            let hue = (key.x1 / BOARD_WIDTH) * 340.0;
            rgb[key.led_index] = hsv_to_rgb(hue, 0.92, 1.0);
        }
    }
    rgb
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
