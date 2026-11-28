//! The TV app's few settings, kept in `webos_settings.json` in the data folder. Each has a
//! measured default, so a first stream needs none of them.

use std::fs;

use serde::{Deserialize, Serialize};

const FILE: &str = "webos_settings.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Codec {
    /// HEVC where the PC offers it, else H.264.
    Auto,
    H264,
    Hevc,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Stream height: 720, 1080, 1440 or 2160 (16:9).
    pub height: u32,
    pub fps: u32,
    /// 0 picks the bitrate from the size and rate.
    pub bitrate_kbps: u32,
    pub codec: Codec,
    pub hdr: bool,
    pub surround: bool,
    pub statistics: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            height: 1080,
            fps: 60,
            bitrate_kbps: 0,
            codec: Codec::Auto,
            hdr: false,
            surround: false,
            statistics: false,
        }
    }
}

pub const HEIGHTS: [u32; 4] = [720, 1080, 1440, 2160];
pub const RATES: [u32; 3] = [30, 60, 120];
/// The bitrates to choose from, up to 300 Mbps; 0 is Automatic.
pub const BITRATES_KBPS: [u32; 15] = [
    0, 5_000, 10_000, 15_000, 20_000, 30_000, 40_000, 50_000, 60_000, 80_000, 100_000, 150_000,
    200_000, 250_000, 300_000,
];

impl Settings {
    pub fn load() -> Self {
        let path = crate::paths::data_dir().join(FILE);
        fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let path = crate::paths::data_dir().join(FILE);
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let tmp = path.with_extension("json.tmp");
            if fs::write(&tmp, text).is_ok() {
                let _ = fs::rename(tmp, path);
            }
        }
    }

    pub fn width(&self) -> u32 {
        self.height * 16 / 9
    }

    /// The bitrate a stream asks for: the chosen one, or Nightjar's default for its size and rate.
    pub fn stream_kbps(&self) -> u32 {
        if self.bitrate_kbps > 0 {
            self.bitrate_kbps
        } else {
            nightjar_policy::bitrate::default_kbps(self.width(), self.height, self.fps)
        }
    }

    pub fn resolution_label(&self) -> String {
        match self.height {
            2160 => "4K (3840×2160)".to_owned(),
            1440 => "1440p (2560×1440)".to_owned(),
            720 => "720p (1280×720)".to_owned(),
            _ => "1080p (1920×1080)".to_owned(),
        }
    }

    pub fn bitrate_label(&self) -> String {
        if self.bitrate_kbps == 0 {
            format!("Automatic ({} Mbps)", self.stream_kbps() / 1000)
        } else {
            format!("{} Mbps", self.bitrate_kbps / 1000)
        }
    }

    pub fn codec_label(&self) -> &'static str {
        match self.codec {
            Codec::Auto => "Automatic",
            Codec::H264 => "H.264",
            Codec::Hevc => "HEVC",
        }
    }
}

/// The next value after `current` in `values`, wrapping around (`step` -1 goes back).
pub fn cycle(values: &[u32], current: u32, step: i32) -> u32 {
    let at = values.iter().position(|v| *v == current).unwrap_or(0) as i32;
    let n = values.len() as i32;
    values[(at + step).rem_euclid(n) as usize]
}
