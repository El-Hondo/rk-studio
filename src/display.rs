//! Image & animated GIF loader, zoom/pan/fit cropper, and big-endian RGB565 encoder
//! for the RK-S98RGB 320×172 TFT display.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use image::codecs::gif::GifDecoder;
use image::imageops::FilterType;
use image::{AnimationDecoder, DynamicImage, ImageFormat, RgbaImage};

use crate::protocol::{DISPLAY_FRAME_BYTES, DISPLAY_HEIGHT, DISPLAY_MAX_FRAMES, DISPLAY_WIDTH};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FitMode {
    /// Fill entire 320×172 display (crops excess edges, supports zoom & pan).
    Cover,
    /// Fit entire image inside 320×172 with black letterbox bars.
    Contain,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CropParams {
    pub fit: FitMode,
    pub zoom: f32,  // 1.0 ..= 8.0
    pub pan_x: f32, // 0.0 ..= 1.0 (0.5 = center)
    pub pan_y: f32, // 0.0 ..= 1.0 (0.5 = center)
}

impl Default for CropParams {
    fn default() -> Self {
        Self {
            fit: FitMode::Cover,
            zoom: 1.0,
            pan_x: 0.5,
            pan_y: 0.5,
        }
    }
}

#[derive(Debug, Clone)]
pub struct LoadedMedia {
    pub path_label: String,
    pub source_frames: Vec<RgbaImage>,
    pub original_frame_count: usize,
    pub delay_ms: u16,
}

impl LoadedMedia {
    pub fn load_from_path(path: &Path) -> Result<Self, String> {
        let path_label = path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());

        let format = ImageFormat::from_path(path).ok();
        let is_gif = matches!(format, Some(ImageFormat::Gif));

        if is_gif {
            let file = File::open(path).map_err(|e| format!("Datei nicht lesbar: {e}"))?;
            let decoder =
                GifDecoder::new(BufReader::new(file)).map_err(|e| format!("GIF-Fehler: {e}"))?;
            let frames = decoder
                .into_frames()
                .collect_frames()
                .map_err(|e| format!("GIF-Frames nicht dekodierbar: {e}"))?;

            if frames.is_empty() {
                return Err("GIF enthält keine Frames.".into());
            }

            let original_frame_count = frames.len();
            let mut raw_frames = Vec::with_capacity(original_frame_count);
            let mut delays_ms = Vec::with_capacity(original_frame_count);

            for frame in frames {
                let (num, den) = frame.delay().numer_denom_ms();
                let ms = if den == 0 { 100 } else { (num / den).max(20) };
                delays_ms.push(ms as u32);
                raw_frames.push(frame.into_buffer());
            }

            // Downsample evenly if the GIF exceeds the keyboard's 60-frame limit,
            // preserving total playback duration.
            let step = original_frame_count.div_ceil(DISPLAY_MAX_FRAMES).max(1);
            let sampled: Vec<RgbaImage> = raw_frames.into_iter().step_by(step).collect();
            let avg_delay = if delays_ms.is_empty() {
                100
            } else {
                let sum: u32 = delays_ms.iter().sum();
                (sum / delays_ms.len() as u32).max(20)
            };
            let delay_ms = if sampled.len() > 1 {
                (avg_delay * step as u32).min(u16::MAX as u32) as u16
            } else {
                0
            };

            return Ok(Self {
                path_label,
                source_frames: sampled,
                original_frame_count,
                delay_ms,
            });
        }

        let img = image::open(path).map_err(|e| format!("Bild konnte nicht geladen werden: {e}"))?;
        Ok(Self {
            path_label,
            source_frames: vec![img.to_rgba8()],
            original_frame_count: 1,
            delay_ms: 0,
        })
    }

    pub fn is_animated(&self) -> bool {
        self.source_frames.len() > 1
    }
}

/// Render one source frame to an exact 320×172 RGBA image using `crop` settings.
pub fn render_frame_rgba(src: &RgbaImage, crop: CropParams) -> RgbaImage {
    let sw = src.width().max(1) as f32;
    let sh = src.height().max(1) as f32;
    let tw = DISPLAY_WIDTH as f32;
    let th = DISPLAY_HEIGHT as f32;

    match crop.fit {
        FitMode::Contain => {
            let scale = (tw / sw).min(th / sh);
            let dw = (sw * scale).round().clamp(1.0, tw) as u32;
            let dh = (sh * scale).round().clamp(1.0, th) as u32;
            let resized = DynamicImage::ImageRgba8(src.clone())
                .resize_exact(dw, dh, FilterType::Lanczos3)
                .to_rgba8();

            let mut canvas = RgbaImage::from_pixel(
                DISPLAY_WIDTH as u32,
                DISPLAY_HEIGHT as u32,
                image::Rgba([0, 0, 0, 255]),
            );
            let ox = (DISPLAY_WIDTH as u32 - dw) / 2;
            let oy = (DISPLAY_HEIGHT as u32 - dh) / 2;
            for y in 0..dh {
                for x in 0..dw {
                    let px = *resized.get_pixel(x, y);
                    // Composite alpha over black
                    let a = px[3] as u32;
                    let r = ((px[0] as u32 * a) / 255) as u8;
                    let g = ((px[1] as u32 * a) / 255) as u8;
                    let b = ((px[2] as u32 * a) / 255) as u8;
                    canvas.put_pixel(ox + x, oy + y, image::Rgba([r, g, b, 255]));
                }
            }
            canvas
        }
        FitMode::Cover => {
            let zoom = crop.zoom.clamp(1.0, 8.0);
            let pan_x = crop.pan_x.clamp(0.0, 1.0);
            let pan_y = crop.pan_y.clamp(0.0, 1.0);

            let scale = (tw / sw).max(th / sh) * zoom;
            let crop_w = (tw / scale).min(sw);
            let crop_h = (th / scale).min(sh);
            let cx = ((sw - crop_w) * pan_x).clamp(0.0, (sw - crop_w).max(0.0));
            let cy = ((sh - crop_h) * pan_y).clamp(0.0, (sh - crop_h).max(0.0));

            let x0 = cx.floor() as u32;
            let y0 = cy.floor() as u32;
            let cw = (crop_w.round() as u32).clamp(1, src.width().saturating_sub(x0).max(1));
            let ch = (crop_h.round() as u32).clamp(1, src.height().saturating_sub(y0).max(1));

            let sub = image::imageops::crop_imm(src, x0, y0, cw, ch).to_image();
            let mut resized = DynamicImage::ImageRgba8(sub)
                .resize_exact(DISPLAY_WIDTH as u32, DISPLAY_HEIGHT as u32, FilterType::Lanczos3)
                .to_rgba8();

            // Composite any transparency over black
            for px in resized.pixels_mut() {
                if px[3] < 255 {
                    let a = px[3] as u32;
                    px[0] = ((px[0] as u32 * a) / 255) as u8;
                    px[1] = ((px[1] as u32 * a) / 255) as u8;
                    px[2] = ((px[2] as u32 * a) / 255) as u8;
                    px[3] = 255;
                }
            }
            resized
        }
    }
}

/// Encode a 320×172 RGBA image into big-endian RGB565 bytes (110,080 bytes) as expected by RK-S98.
pub fn encode_rgb565_be(frame: &RgbaImage) -> Vec<u8> {
    assert_eq!(frame.width() as usize, DISPLAY_WIDTH);
    assert_eq!(frame.height() as usize, DISPLAY_HEIGHT);

    let mut out = Vec::with_capacity(DISPLAY_FRAME_BYTES);
    for px in frame.pixels() {
        let r5 = (px[0] as u16) >> 3;
        let g6 = (px[1] as u16) >> 2;
        let b5 = (px[2] as u16) >> 3;
        let rgb565 = (r5 << 11) | (g6 << 5) | b5;
        let [hi, lo] = rgb565.to_be_bytes();
        out.push(hi);
        out.push(lo);
    }
    out
}

/// Quantize RGBA pixels to RGB565 fidelity so the GUI preview matches the physical TFT screen.
pub fn quantize_preview_rgba(frame: &RgbaImage) -> Vec<u8> {
    let mut out = Vec::with_capacity(DISPLAY_WIDTH * DISPLAY_HEIGHT * 4);
    for px in frame.pixels() {
        let r = px[0] & 0xF8;
        let g = px[1] & 0xFC;
        let b = px[2] & 0xF8;
        out.push(r | (r >> 5));
        out.push(g | (g >> 6));
        out.push(b | (b >> 5));
        out.push(255);
    }
    out
}

/// Generate a crisp built-in RK-S98 test banner (320×172) for quick testing without picking a file.
pub fn generate_sample_banner() -> LoadedMedia {
    let mut img = RgbaImage::new(DISPLAY_WIDTH as u32, DISPLAY_HEIGHT as u32);
    for y in 0..DISPLAY_HEIGHT as u32 {
        for x in 0..DISPLAY_WIDTH as u32 {
            let fx = x as f32 / DISPLAY_WIDTH as f32;
            let fy = y as f32 / DISPLAY_HEIGHT as f32;
            // Smooth deep-space to cyan-magenta neon horizon
            let r = (18.0 + 180.0 * fx * (1.0 - fy * 0.6)) as u8;
            let g = (24.0 + 140.0 * (1.0 - fx) * fy) as u8;
            let b = (65.0 + 185.0 * (0.35 + 0.65 * fy)) as u8;
            img.put_pixel(x, y, image::Rgba([r, g, b, 255]));
        }
    }
    // Draw a crisp border
    for x in 6..(DISPLAY_WIDTH as u32 - 6) {
        img.put_pixel(x, 6, image::Rgba([255, 255, 255, 255]));
        img.put_pixel(x, DISPLAY_HEIGHT as u32 - 7, image::Rgba([255, 255, 255, 255]));
    }
    for y in 6..(DISPLAY_HEIGHT as u32 - 6) {
        img.put_pixel(6, y, image::Rgba([255, 255, 255, 255]));
        img.put_pixel(DISPLAY_WIDTH as u32 - 7, y, image::Rgba([255, 255, 255, 255]));
    }
    LoadedMedia {
        path_label: "RK-S98 Test-Farbverlauf (320×172)".into(),
        source_frames: vec![img],
        original_frame_count: 1,
        delay_ms: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb565_encoding_is_big_endian_and_exact_size() {
        let mut img = RgbaImage::from_pixel(
            DISPLAY_WIDTH as u32,
            DISPLAY_HEIGHT as u32,
            image::Rgba([0, 0, 0, 255]),
        );
        // Pure red (0xF800), pure green (0x07E0), pure blue (0x001F), white (0xFFFF)
        img.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
        img.put_pixel(1, 0, image::Rgba([0, 255, 0, 255]));
        img.put_pixel(2, 0, image::Rgba([0, 0, 255, 255]));
        img.put_pixel(3, 0, image::Rgba([255, 255, 255, 255]));
        let raw = encode_rgb565_be(&img);
        assert_eq!(raw.len(), DISPLAY_FRAME_BYTES);
        assert_eq!(&raw[0..8], &[0xF8, 0x00, 0x07, 0xE0, 0x00, 0x1F, 0xFF, 0xFF]);
    }
}
