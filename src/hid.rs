//! Pure-Rust Linux `hidraw` transport and HID report-descriptor verifier.
//!
//! Zero C-library dependencies (`no libudev`, `no libhidapi`). Discovers Royal Kludge
//! (`VID 0x258A`) keyboards via `/sys/class/hidraw`, verifies that the interface exposes
//! Feature Report `0x09` with a 519-byte payload (520 bytes including the report ID),
//! and performs bounded `HIDIOCSFEATURE` / `HIDIOCGFEATURE` / `poll+read` I/O.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

pub const VENDOR_ID: u16 = 0x258A;
pub const REPORT_ID: u8 = 0x09;
pub const REPORT_SIZE: usize = 520;
pub const FEATURE_PAYLOAD_SIZE: usize = REPORT_SIZE - 1; // 519 bytes excluding report ID

#[derive(Debug, Clone)]
pub struct DeviceInfo {
    pub dev_path: PathBuf,
    pub node: String,
    pub vid: u16,
    pub pid: u16,
    pub name: String,
    pub phys: String,
    pub model_label: String,
    pub supported: bool,
    pub detail: String,
}

impl DeviceInfo {
    pub fn display_title(&self) -> String {
        format!("{} ({:04X}:{:04X})", self.model_label, self.vid, self.pid)
    }
}

pub fn model_name_for_pid(pid: u16) -> &'static str {
    match pid {
        0x01BF => "RK-S98RGB ISO",
        0x01AF => "RK-S98RGB ANSI",
        0x0174 => "RK-S98RGB",
        0x0224 => "RK-S98 DE",
        0x022F | 0x023F | 0x0240 => "RK-S98",
        0x01A2 | 0x01D6 | 0x01F5 => "RK-M87",
        _ => "Royal Kludge Keyboard",
    }
}

/// Parse a raw USB HID report descriptor and return a map of `report_id -> payload_bytes`
/// for all declared Feature reports (excluding the 1-byte report ID itself).
pub fn parse_feature_report_sizes(descriptor: &[u8]) -> Result<HashMap<u8, usize>, String> {
    let mut sizes_bits: HashMap<u8, usize> = HashMap::new();
    let mut report_size: usize = 0; // global tag 7
    let mut report_id: u8 = 0; // global tag 8
    let mut report_count: usize = 0; // global tag 9
    let mut stack: Vec<(usize, u8, usize)> = Vec::new();

    let mut i = 0usize;
    while i < descriptor.len() {
        let prefix = descriptor[i];
        i += 1;

        if prefix == 0xFE {
            // Long item: [0xFE, data_size, long_item_tag, data...]
            if i + 2 > descriptor.len() {
                return Err("Truncated long item in HID report descriptor".into());
            }
            let data_len = descriptor[i] as usize;
            i += 2 + data_len;
            continue;
        }

        let len = match prefix & 0x03 {
            0 => 0,
            1 => 1,
            2 => 2,
            _ => 4,
        };
        if i + len > descriptor.len() {
            return Err("Truncated HID report descriptor".into());
        }

        let mut value: u32 = 0;
        for b in 0..len {
            value |= (descriptor[i + b] as u32) << (8 * b);
        }
        i += len;

        let kind = (prefix >> 2) & 0x03;
        let tag = prefix >> 4;

        match (kind, tag) {
            // Global items
            (1, 7) => report_size = value as usize,
            (1, 8) => report_id = (value & 0xFF) as u8,
            (1, 9) => report_count = value as usize,
            (1, 10) => stack.push((report_size, report_id, report_count)),
            (1, 11) => {
                let (rs, rid, rc) = stack
                    .pop()
                    .ok_or_else(|| "Unbalanced POP in HID report descriptor".to_string())?;
                report_size = rs;
                report_id = rid;
                report_count = rc;
            }
            // Main Feature item (tag 11 = 0xB0)
            (0, 11) => {
                *sizes_bits.entry(report_id).or_insert(0) += report_size * report_count;
            }
            _ => {}
        }
    }

    Ok(sizes_bits
        .into_iter()
        .map(|(id, bits)| (id, bits.div_ceil(8)))
        .collect())
}

fn parse_hid_id(val: &str) -> Option<(u16, u16)> {
    // Format: 0003:0000258A:000001BF
    let mut parts = val.split(':');
    let _bus = parts.next()?;
    let vid = u32::from_str_radix(parts.next()?, 16).ok()? as u16;
    let pid = u32::from_str_radix(parts.next()?, 16).ok()? as u16;
    Some((vid, pid))
}

/// Discover all connected `0x258A` hidraw interfaces and identify those supporting
/// the 520-byte Report `0x09` control protocol.
pub fn discover() -> Vec<DeviceInfo> {
    let mut devices = Vec::new();
    let entries = match fs::read_dir("/sys/class/hidraw") {
        Ok(e) => e,
        Err(_) => return devices,
    };

    for entry in entries.flatten() {
        let node = entry.file_name().to_string_lossy().into_owned();
        if !node.starts_with("hidraw") {
            continue;
        }
        let sys_dev = entry.path().join("device");
        let uevent = match fs::read_to_string(sys_dev.join("uevent")) {
            Ok(s) => s,
            Err(_) => continue,
        };

        let mut vid_pid: Option<(u16, u16)> = None;
        let mut name = String::new();
        let mut phys = String::new();

        for line in uevent.lines() {
            if let Some(v) = line.strip_prefix("HID_ID=") {
                vid_pid = parse_hid_id(v.trim());
            } else if let Some(v) = line.strip_prefix("HID_NAME=") {
                name = v.trim().to_string();
            } else if let Some(v) = line.strip_prefix("HID_PHYS=") {
                phys = v.trim().to_string();
            }
        }

        let Some((vid, pid)) = vid_pid else {
            continue;
        };
        if vid != VENDOR_ID {
            continue;
        }

        let rdesc_path = sys_dev.join("report_descriptor");
        let (supported, detail) = match fs::read(&rdesc_path) {
            Ok(bytes) => match parse_feature_report_sizes(&bytes) {
                Ok(sizes) => {
                    if sizes.get(&REPORT_ID) == Some(&FEATURE_PAYLOAD_SIZE) {
                        (
                            true,
                            format!("Report 0x09 ({FEATURE_PAYLOAD_SIZE}B Feature) verifiziert"),
                        )
                    } else if sizes.is_empty() {
                        (false, "Boot-Tastatur-Interface (keine Feature-Reports)".into())
                    } else {
                        (
                            false,
                            format!("Nicht unterstützte Feature-Reports: {sizes:?}"),
                        )
                    }
                }
                Err(e) => (false, format!("Deskriptor-Fehler: {e}")),
            },
            Err(e) => (false, format!("Deskriptor nicht lesbar: {e}")),
        };

        devices.push(DeviceInfo {
            dev_path: PathBuf::from(format!("/dev/{node}")),
            node,
            vid,
            pid,
            name: if name.is_empty() {
                "SINO WEALTH Gaming Keyboard".into()
            } else {
                name
            },
            phys,
            model_label: model_name_for_pid(pid).to_string(),
            supported,
            detail,
        });
    }

    // Sort supported devices first, then by node name
    devices.sort_by(|a, b| (!a.supported, &a.node).cmp(&(!b.supported, &b.node)));
    devices
}

/// Find the first verified Report-0x09 keyboard interface.
pub fn find_supported() -> Result<DeviceInfo, String> {
    let all = discover();
    if let Some(dev) = all.iter().find(|d| d.supported) {
        return Ok(dev.clone());
    }
    if all.is_empty() {
        Err("Keine Royal Kludge Tastatur (VID 258A) gefunden. Ist sie per USB-Kabel verbunden?".into())
    } else {
        Err(format!(
            "Tastatur {:04X}:{:04X} gefunden, aber kein kompatibles Report-0x09-Steuerinterface (nur Kabelmodus unterstützt).",
            all[0].vid, all[0].pid
        ))
    }
}

const fn ioc_wr(ty: u8, nr: u8, size: usize) -> libc::Ioctl {
    ((3u64 << 30) | ((ty as u64) << 8) | (nr as u64) | ((size as u64) << 16)) as libc::Ioctl
}

const HIDIOCSFEATURE_520: libc::Ioctl = ioc_wr(b'H', 0x06, REPORT_SIZE);
const HIDIOCGFEATURE_520: libc::Ioctl = ioc_wr(b'H', 0x07, REPORT_SIZE);

/// Live handle to the verified `/dev/hidraw*` vendor control interface.
pub struct HidTransport {
    file: File,
    pub info: DeviceInfo,
}

impl HidTransport {
    pub fn open(info: &DeviceInfo) -> Result<Self, String> {
        if !info.supported {
            return Err(format!(
                "Verweigere Zugriff auf nicht verifiziertes Interface {}",
                info.dev_path.display()
            ));
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&info.dev_path)
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::PermissionDenied {
                    format!(
                        "Kein Schreibzugriff auf {}. Bitte udev-Regel (99-rk-s98.rules) installieren und Tastatur neu anstecken.",
                        info.dev_path.display()
                    )
                } else {
                    format!("Kann {} nicht öffnen: {e}", info.dev_path.display())
                }
            })?;
        Ok(Self {
            file,
            info: info.clone(),
        })
    }

    pub fn open_default() -> Result<Self, String> {
        let info = find_supported()?;
        Self::open(&info)
    }

    /// Send a 520-byte Report `0x09` Feature Report via `HIDIOCSFEATURE` (with 3x retry like the official driver).
    pub fn send_feature(&self, report: &[u8; REPORT_SIZE]) -> Result<(), String> {
        if report[0] != REPORT_ID {
            return Err(format!(
                "Ungültige Report-ID 0x{:02X} (erwartet 0x{:02X})",
                report[0], REPORT_ID
            ));
        }
        let mut last_err = String::new();
        for attempt in 0..3 {
            let mut buf = *report;
            let ret =
                unsafe { libc::ioctl(self.file.as_raw_fd(), HIDIOCSFEATURE_520, buf.as_mut_ptr()) };
            if ret >= 0 {
                return Ok(());
            }
            let err = std::io::Error::last_os_error();
            last_err = format!("USB-Feature-Send fehlgeschlagen: {err}");
            if attempt < 2 {
                thread::sleep(Duration::from_millis(75));
            }
        }
        Err(last_err)
    }

    /// Read a 520-byte Report `0x09` Feature Report via `HIDIOCGFEATURE` (with 3x retry).
    pub fn get_feature(&self) -> Result<[u8; REPORT_SIZE], String> {
        let mut last_err = String::new();
        for attempt in 0..3 {
            let mut buf = [0u8; REPORT_SIZE];
            buf[0] = REPORT_ID;
            let ret =
                unsafe { libc::ioctl(self.file.as_raw_fd(), HIDIOCGFEATURE_520, buf.as_mut_ptr()) };
            if ret >= 0 {
                return Ok(buf);
            }
            let err = std::io::Error::last_os_error();
            last_err = format!("USB-Feature-Read fehlgeschlagen: {err}");
            if attempt < 2 {
                thread::sleep(Duration::from_millis(75));
            }
        }
        Err(last_err)
    }

    /// Send a request report, wait briefly for firmware processing, and read back the response.
    pub fn exchange(&self, request: &[u8; REPORT_SIZE]) -> Result<[u8; REPORT_SIZE], String> {
        self.send_feature(request)?;
        thread::sleep(Duration::from_millis(65));
        let resp = self.get_feature()?;
        thread::sleep(Duration::from_millis(35));
        Ok(resp)
    }

    /// Poll for a single HID input report with timeout in milliseconds.
    /// Returns `Ok(None)` on timeout.
    pub fn read_input(&mut self, timeout_ms: i32) -> Result<Option<Vec<u8>>, String> {
        let mut pfd = libc::pollfd {
            fd: self.file.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let ready = unsafe { libc::poll(&mut pfd, 1, timeout_ms.max(0)) };
        if ready < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::Interrupted {
                return Ok(None);
            }
            return Err(format!("USB-Poll fehlgeschlagen: {err}"));
        }
        if ready == 0 {
            return Ok(None);
        }
        let mut buf = [0u8; 64];
        let n = self
            .file
            .read(&mut buf)
            .map_err(|e| format!("USB-Input-Read fehlgeschlagen: {e}"))?;
        if n == 0 {
            return Ok(None);
        }
        Ok(Some(buf[..n].to_vec()))
    }

    /// Drain any stale queued input reports before starting an ACK-paced transfer.
    pub fn drain_inputs(&mut self) {
        for _ in 0..64 {
            match self.read_input(1) {
                Ok(Some(_)) => continue,
                _ => break,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rk_s98_descriptor() {
        // Excerpt from live 258a:01bf /dev/hidraw7 vendor collections:
        // Report 5 (5B), Report 6 (1031B), Report 9 (7B Input + 519B Feature)
        let desc: &[u8] = &[
            0x06, 0x00, 0xFF, 0x09, 0x01, 0xA1, 0x01, 0x85, 0x05, 0x15, 0x00, 0x26, 0xFF, 0x00,
            0x19, 0x00, 0x29, 0xFF, 0x75, 0x08, 0x95, 0x05, 0xB1, 0x02, 0xC0, 0x06, 0x00, 0xFF,
            0x09, 0x01, 0xA1, 0x01, 0x85, 0x06, 0x15, 0x00, 0x26, 0xFF, 0x00, 0x19, 0x01, 0x29,
            0x02, 0x75, 0x08, 0x96, 0x07, 0x04, 0xB1, 0x02, 0xC0, 0x06, 0x02, 0xFF, 0x09, 0x02,
            0xA1, 0x01, 0x85, 0x09, 0x15, 0x00, 0x26, 0xFF, 0x00, 0x75, 0x08, 0x95, 0x07, 0x09,
            0x02, 0x81, 0x00, 0x15, 0x00, 0x26, 0xFF, 0x00, 0x19, 0x01, 0x29, 0x02, 0x75, 0x08,
            0x96, 0x07, 0x02, 0xB1, 0x02, 0xC0,
        ];
        let sizes = parse_feature_report_sizes(desc).unwrap();
        assert_eq!(sizes.get(&0x05), Some(&5));
        assert_eq!(sizes.get(&0x06), Some(&1031));
        assert_eq!(sizes.get(&0x09), Some(&519));
    }
}
