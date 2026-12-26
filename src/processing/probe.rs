#[cfg(feature = "ffmpeg")]
pub(super) use super::probe_tools::*;
use super::{
    client::{Request, private},
    diagnostic::*,
};
use crate::{Canvas, MediaError};
use std::{path::Path, time::Duration};

/// Type of a container stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamKind {
    /// Video or an attached picture.
    Video,
    /// Audio.
    Audio,
    /// Subtitles, attachments and other streams.
    Other,
}
/// Metadata for one stream, in container order.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct StreamInfo {
    /// Media type.
    pub kind: StreamKind,
    /// FFmpeg codec name.
    pub codec: String,
    /// Whether the stream contains cover art.
    pub attached_picture: bool,
    /// Signed start timestamp in microseconds.
    pub start_us: Option<i64>,
    /// Stream duration when reported.
    pub duration: Option<Duration>,
    /// Encoded raster when available.
    pub canvas: Option<Canvas>,
    /// Reported frame count.
    pub frame_count: Option<u64>,
    /// Audio sample rate.
    pub sample_rate_hz: Option<u32>,
    /// Audio channel count.
    pub channels: Option<u32>,
}
impl StreamInfo {
    /// Constructs stream metadata with no optional measurements or cover-art disposition.
    pub fn new(kind: StreamKind, codec: impl Into<String>) -> Self {
        Self {
            kind,
            codec: codec.into(),
            attached_picture: false,
            start_us: None,
            duration: None,
            canvas: None,
            frame_count: None,
            sample_rate_hz: None,
            channels: None,
        }
    }
}
/// Container duration and streams.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct MediaInfo {
    /// Container duration when available.
    pub container_duration: Option<Duration>,
    /// Streams in demuxer order.
    pub streams: Vec<StreamInfo>,
}
impl MediaInfo {
    /// Constructs container metadata from its measured duration and ordered streams.
    pub fn new(container_duration: Option<Duration>, streams: Vec<StreamInfo>) -> Self {
        Self {
            container_duration,
            streams,
        }
    }
    /// Returns the first video stream excluding attached cover art.
    pub fn picture(&self) -> Option<&StreamInfo> {
        self.streams
            .iter()
            .find(|s| s.kind == StreamKind::Video && !s.attached_picture)
    }
    /// Returns the first audio stream.
    pub fn audio(&self) -> Option<&StreamInfo> {
        self.streams.iter().find(|s| s.kind == StreamKind::Audio)
    }
    /// Rounds a positive picture duration at the supplied positive frame rate, with a minimum of one frame.
    pub fn duration_frames(&self, fps: u32) -> Result<u32, MediaError> {
        if fps == 0 {
            return Err(super::image::invalid(
                "duration_frames",
                "fps must be positive",
            ));
        }
        let seconds = self
            .picture()
            .ok_or_else(|| bad("duration_frames", "missing picture stream"))?
            .duration
            .or(self.container_duration)
            .filter(|d| !d.is_zero())
            .ok_or_else(|| bad("duration_frames", "missing positive picture duration"))?;
        let frames = (seconds.as_nanos() * u128::from(fps) + 500_000_000) / 1_000_000_000;
        u32::try_from(frames.max(1))
            .map_err(|_| bad("duration_frames", "picture frame count overflow"))
    }
}
/// Required profile for decode validation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MediaProfile {
    /// Decodable primary audio.
    Audio,
    /// Decodable PNG, JPEG or WebP still.
    Image,
    /// Decodable primary picture.
    Video,
    /// Decodable PNG.
    Png,
    /// Stereo 48 kHz PCM24 WAV.
    WavPcm24Stereo48Khz,
    /// Exactly one H.264 picture and one AAC track in MP4.
    Mp4H264Aac,
}
/// Reads local container and stream metadata.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ProbeMedia<'a> {
    /// Local input file.
    pub(super) input: &'a Path,
}
impl<'a> ProbeMedia<'a> {
    /// Returns the requested input.
    pub fn input(&self) -> &'a Path {
        self.input
    }

    /// Constructs the required inputs for ProbeMedia.
    pub fn new(input: &'a Path) -> Self {
        Self { input }
    }
}
impl private::Sealed for ProbeMedia<'_> {}
impl Request for ProbeMedia<'_> {
    type Output = MediaInfo;
    const OPERATION: &'static str = "probe_media";
}
/// Fully decodes a local file against a media profile.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ValidateMedia<'a> {
    /// Local input file.
    pub(super) input: &'a Path,
    /// Expected media profile.
    pub(super) expected: MediaProfile,
}
impl<'a> ValidateMedia<'a> {
    /// Returns the requested input.
    pub fn input(&self) -> &'a Path {
        self.input
    }
    /// Returns the requested expected.
    pub fn expected(&self) -> MediaProfile {
        self.expected
    }

    /// Constructs the required inputs for ValidateMedia.
    pub fn new(input: &'a Path, expected: MediaProfile) -> Self {
        Self { input, expected }
    }
}
impl private::Sealed for ValidateMedia<'_> {}
impl Request for ValidateMedia<'_> {
    type Output = ();
    const OPERATION: &'static str = "validate_media";
}
pub(super) fn bad(op: &'static str, msg: &str) -> MediaError {
    Diagnostic::new(Stage::Probe, Issue::MalformedProbe).error(op, msg)
}
