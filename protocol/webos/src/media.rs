//! The stream's decoder and audio output on the TV: video frames go to NDL as they are, Opus is
//! decoded to PCM and fed to the same NDL load, so both play on one clock.

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use nightjar_core::control::HdrMetadata;
use nightjar_core::sdp::{
    AudioConfiguration, VIDEO_FORMAT_MASK_AV1, VIDEO_FORMAT_MASK_H264, VIDEO_FORMAT_MASK_H265,
};
use nightjar_core::session::{
    AudioRenderer, AudioSetup, DecodeStatus, VideoDecoder, VideoSetup,
};
use nightjar_core::video::Frame;

use crate::logf;
use crate::ndl::{self, HdrInfo};
use crate::opus;

/// What the decoder, the audio output and the stream's listener share.
pub struct MediaShared {
    channels: u8,
    hdr_asked: bool,
    error: Mutex<String>,
    codec: Mutex<&'static str>,
    hdr_active: AtomicBool,
    need_idr: AtomicBool,
    pub frames: AtomicU64,
    /// The control messages the host announced for this stream (launch curtain, Quick Suspend,
    /// Instant Replay …).
    pub control_messages: Mutex<Vec<u16>>,
    pub video_errors: AtomicU64,
    pub audio_errors: AtomicU64,
    /// NDL's render buffer after the last frame, and the most since the statistics last read it;
    /// -1 while unknown.
    render_now: AtomicI32,
    render_max: AtomicI32,
}

impl MediaShared {
    pub fn new(audio: AudioConfiguration, hdr_asked: bool) -> Arc<Self> {
        Arc::new(Self {
            channels: audio.channel_count,
            hdr_asked,
            error: Mutex::new(String::new()),
            codec: Mutex::new("?"),
            hdr_active: AtomicBool::new(false),
            need_idr: AtomicBool::new(false),
            frames: AtomicU64::new(0),
            control_messages: Mutex::new(Vec::new()),
            video_errors: AtomicU64::new(0),
            audio_errors: AtomicU64::new(0),
            render_now: AtomicI32::new(-1),
            render_max: AtomicI32::new(-1),
        })
    }

    fn fail(&self, message: String) {
        logf!("media: {message}");
        *self.error.lock().unwrap_or_else(|p| p.into_inner()) = message;
    }

    /// The pictures waiting in the TV's render buffer: (after the last frame, the most since the
    /// last call). None where NDL doesn't tell.
    pub fn take_render_buffer(&self) -> Option<(i32, i32)> {
        let now = self.render_now.load(Ordering::Relaxed);
        let most = self.render_max.swap(now, Ordering::Relaxed);
        (now >= 0).then_some((now, most.max(now)))
    }

    pub fn take_error(&self) -> String {
        std::mem::take(&mut *self.error.lock().unwrap_or_else(|p| p.into_inner()))
    }

    pub fn codec_name(&self) -> &'static str {
        *self.codec.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn offers(&self, message: u16) -> bool {
        self.control_messages
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains(&message)
    }

    pub fn hdr_active(&self) -> bool {
        self.hdr_active.load(Ordering::Relaxed)
    }

    /// The host turned HDR on or off; its metadata (Sunshine sends it) goes to the decoder.
    pub fn set_hdr(&self, enabled: bool, metadata: Option<HdrMetadata>) {
        let Ok(ndl) = ndl::ndl() else {
            return;
        };
        let was = self.hdr_active.swap(enabled && self.hdr_asked, Ordering::Relaxed);
        if enabled && self.hdr_asked {
            ndl.set_hdr(Some(hdr_info(metadata.as_ref())));
        } else if was {
            ndl.set_hdr(None);
            // Leaving HDR reloads the decoder: the next picture must be a key frame.
            self.need_idr.store(true, Ordering::Relaxed);
        }
    }

    pub fn unload(&self) {
        if let Ok(ndl) = ndl::ndl() {
            ndl.unload();
        }
    }
}

/// HDR10 for NDL from the host's mastering metadata (red, green, blue in 1/50000), or
/// moonlight-tv's defaults for a host that sends none.
fn hdr_info(meta: Option<&HdrMetadata>) -> HdrInfo {
    const LUMINANCE_SCALE: u32 = 10_000;
    let mut info = match meta.filter(|m| m.max_display_luminance > 0) {
        Some(m) => {
            let [r, g, b] = m.display_primaries;
            HdrInfo {
                display_primaries_x0: u32::from(g.0),
                display_primaries_y0: u32::from(g.1),
                display_primaries_x1: u32::from(b.0),
                display_primaries_y1: u32::from(b.1),
                display_primaries_x2: u32::from(r.0),
                display_primaries_y2: u32::from(r.1),
                white_point_x: u32::from(m.white_point.0),
                white_point_y: u32::from(m.white_point.1),
                max_display_mastering_luminance: u32::from(m.max_display_luminance)
                    * LUMINANCE_SCALE,
                min_display_mastering_luminance: u32::from(m.min_display_luminance),
                max_content_light_level: u32::from(m.max_content_light_level),
                max_pic_average_light_level: u32::from(m.max_frame_average_light_level),
                ..Default::default()
            }
        }
        None => HdrInfo {
            display_primaries_x0: 13250,
            display_primaries_y0: 34500,
            display_primaries_x1: 7500,
            display_primaries_y1: 3000,
            display_primaries_x2: 34000,
            display_primaries_y2: 16000,
            white_point_x: 15635,
            white_point_y: 16450,
            max_display_mastering_luminance: 1000 * LUMINANCE_SCALE,
            min_display_mastering_luminance: 50,
            max_content_light_level: 1000,
            max_pic_average_light_level: 400,
            ..Default::default()
        },
    };
    // SMPTE ST 2084, BT.2020, BT.2020 non-constant luminance.
    info.transfer_characteristics = 16;
    info.color_primaries = 9;
    info.matrix_coeffs = 9;
    info
}

struct NdlVideo {
    shared: Arc<MediaShared>,
}

impl VideoDecoder for NdlVideo {
    fn setup(&mut self, setup: &VideoSetup) -> Result<(), i32> {
        let (codec, name) = if setup.format & VIDEO_FORMAT_MASK_H265 != 0 {
            (ndl::VIDEO_H265, "HEVC")
        } else if setup.format & VIDEO_FORMAT_MASK_AV1 != 0 {
            (ndl::VIDEO_AV1, "AV1")
        } else if setup.format & VIDEO_FORMAT_MASK_H264 != 0 {
            (ndl::VIDEO_H264, "H.264")
        } else {
            self.shared
                .fail(format!("the PC chose a format the TV cannot decode (0x{:x})", setup.format));
            return Err(-1);
        };
        *self.shared.codec.lock().unwrap_or_else(|p| p.into_inner()) = name;
        let ndl = ndl::ndl().map_err(|e| {
            self.shared.fail(e);
            -1
        })?;
        ndl.load(setup.width, setup.height, codec, self.shared.channels)
            .map_err(|e| {
                self.shared.fail(e);
                -1
            })?;
        logf!(
            "video: {}x{} @ {} {name}, format 0x{:x}",
            setup.width,
            setup.height,
            setup.fps,
            setup.format
        );
        Ok(())
    }

    fn submit(&mut self, frame: &Frame) -> DecodeStatus {
        let Ok(ndl) = ndl::ndl() else {
            return DecodeStatus::NeedIdr;
        };
        if self.shared.need_idr.swap(false, Ordering::Relaxed) {
            return DecodeStatus::NeedIdr;
        }
        match ndl.play_video(frame.data()) {
            Ok(()) => {
                self.shared.frames.fetch_add(1, Ordering::Relaxed);
                if let Some(length) = ndl.render_buffer() {
                    self.shared.render_now.store(length, Ordering::Relaxed);
                    self.shared.render_max.fetch_max(length, Ordering::Relaxed);
                }
                DecodeStatus::Ok
            }
            Err(e) => {
                if self.shared.video_errors.fetch_add(1, Ordering::Relaxed) < 10 {
                    logf!("video: NDL refused frame {}: {e}", frame.number);
                }
                DecodeStatus::NeedIdr
            }
        }
    }

    /// A lost frame is recovered with reference frame invalidation (HEVC and AV1, announced in
    /// `stream.rs`), as Aurora does on the same decoder: the PC sends a frame from an older
    /// reference instead of a full key frame, 4 to 8 times larger, that stalls the stream.
    fn recovers_with_rfi(&self) -> bool {
        true
    }

    fn cleanup(&mut self) {
        self.shared.unload();
    }
}

struct NdlAudio {
    shared: Arc<MediaShared>,
    decoder: Option<opus::Decoder>,
    pcm: Vec<i16>,
}

impl AudioRenderer for NdlAudio {
    fn init(&mut self, setup: &AudioSetup) -> Result<(), i32> {
        let decoder = opus::Decoder::new(&setup.opus, setup.samples_per_frame as usize).map_err(|e| {
            self.shared.fail(e);
            -1
        })?;
        let channels = setup.opus.channel_count;
        if let Ok(ndl) = ndl::ndl() {
            match ndl.ensure_channels(channels) {
                Ok(true) => {
                    logf!("audio: reloaded for {channels} channels");
                    self.shared.need_idr.store(true, Ordering::Relaxed);
                }
                Ok(false) => {}
                Err(e) => {
                    self.shared.fail(e);
                    return Err(-1);
                }
            }
        }
        logf!(
            "audio: opus {} channels, {} streams, {} samples per packet",
            channels,
            setup.opus.streams,
            setup.samples_per_frame
        );
        self.decoder = Some(decoder);
        Ok(())
    }

    fn play(&mut self, packet: Option<&[u8]>) {
        let Some(decoder) = self.decoder.as_mut() else {
            return;
        };
        decoder.decode(packet, &mut self.pcm);
        let Ok(ndl) = ndl::ndl() else {
            return;
        };
        if let Err(e) = ndl.play_audio(&self.pcm)
            && self.shared.audio_errors.fetch_add(1, Ordering::Relaxed) < 10
        {
            logf!("audio: NDL refused a packet: {e}");
        }
    }

    fn cleanup(&mut self) {
        self.decoder = None;
    }
}

pub fn video_decoder(shared: Arc<MediaShared>) -> Box<dyn VideoDecoder> {
    Box::new(NdlVideo { shared })
}

pub fn audio_renderer(shared: Arc<MediaShared>) -> Box<dyn AudioRenderer> {
    Box::new(NdlAudio {
        shared,
        decoder: None,
        pcm: Vec::new(),
    })
}
