use super::{
    MediaProcessor,
    client::ExecuteLocal,
    diagnostic::*,
    probe::{MediaInfo, MediaProfile, ProbeMedia, StreamInfo, StreamKind, ValidateMedia, bad},
    tools::{self, Runner},
};
use crate::{Canvas, MediaError};
use serde::Deserialize;
use std::{path::Path, time::Duration};

pub(super) const AUDIO: &str = "wav,mp3,flac,ogg,mov,aac,aiff";
const FORMATS: &str = "wav,mp3,flac,ogg,mov,aac,aiff,matroska,webm,png_pipe,jpeg_pipe,webp_pipe";
impl ExecuteLocal<ProbeMedia<'_>> for MediaProcessor {
    async fn execute(&self, req: ProbeMedia<'_>) -> Result<MediaInfo, MediaError> {
        if let Some(info) = super::still_codec::probe(req.input).await? {
            return Ok(info);
        }
        metadata(self, req.input, "probe_media").await
    }
}
impl ExecuteLocal<ValidateMedia<'_>> for MediaProcessor {
    async fn execute(&self, req: ValidateMedia<'_>) -> Result<(), MediaError> {
        if matches!(req.expected, MediaProfile::Image)
            && super::lossless_jpeg::normalize(self, req.input.into(), 0)
                .await?
                .is_some()
        {
            return Ok(());
        }
        verify(self, "validate_media", req.input, req.expected).await
    }
}

#[derive(Deserialize)]
struct ProbeOutput {
    streams: Vec<WireStream>,
    format: WireFormat,
}
#[derive(Deserialize)]
struct WireFormat {
    duration: Option<String>,
    #[serde(default)]
    tags: std::collections::BTreeMap<String, String>,
}
#[derive(Deserialize)]
struct WireStream {
    codec_type: String,
    color_transfer: Option<String>,
    codec_name: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    duration: Option<String>,
    start_time: Option<String>,
    nb_frames: Option<String>,
    sample_rate: Option<String>,
    channels: Option<u32>,
    disposition: Disposition,
}
#[derive(Deserialize)]
struct Disposition {
    attached_pic: u8,
}
fn positive_time(raw: Option<String>, op: &'static str) -> Result<Option<Duration>, MediaError> {
    optional::<f64>(raw, op, "invalid duration")?
        .map(|n| Duration::try_from_secs_f64(n).map_err(|_| bad(op, "invalid duration")))
        .transpose()
}
fn optional<T: std::str::FromStr>(
    v: Option<String>,
    op: &'static str,
    field: &str,
) -> Result<Option<T>, MediaError> {
    v.filter(|s| s != "N/A")
        .map(|s| s.parse().map_err(|_| bad(op, field)))
        .transpose()
}
fn micros(raw: &str, op: &'static str) -> Result<i64, MediaError> {
    let v = raw
        .parse::<f64>()
        .map_err(|_| bad(op, "invalid timestamp"))?
        * 1e6;
    if !v.is_finite() || v.abs() >= i64::MAX as f64 {
        return Err(bad(op, "timestamp out of range"));
    }
    Ok(v.round() as i64)
}
/// Convert typed ffprobe metadata while rejecting malformed measurements.
async fn read(
    r: &impl Runner,
    path: &Path,
    op: &'static str,
    formats: &str,
    require_sdr: bool,
) -> Result<(MediaInfo, Option<String>), MediaError> {
    let mut cmd = tools::command(Tool::Ffprobe);
    cmd.args(["-show_entries","format=duration:format_tags=major_brand:stream=codec_name,codec_type,color_transfer,width,height,start_time,duration,nb_frames,sample_rate,channels:stream_disposition=attached_pic","-of","json"]);
    tools::input(&mut cmd, formats, path, op)?;
    let bytes = r
        .run(op, LocalStage::Probe, Tool::Ffprobe, cmd, 4 * 1024 * 1024)
        .await?;
    let raw: ProbeOutput = serde_json::from_slice(&bytes).map_err(|e| {
        bad(op, "invalid ffprobe metadata").with_source(MediaError::new(
            crate::ErrorKind::Deserialize,
            format!("JSON error at line {} column {}", e.line(), e.column()),
        ))
    })?;
    let mut streams = Vec::new();
    let mut first_picture = true;
    for s in raw.streams {
        if require_sdr
            && first_picture
            && s.codec_type == "video"
            && s.disposition.attached_pic == 0
        {
            check_sdr(s.color_transfer.as_deref(), op)?;
            first_picture = false;
        }
        let kind = match s.codec_type.as_str() {
            "video" => StreamKind::Video,
            "audio" => StreamKind::Audio,
            _ => StreamKind::Other,
        };
        let canvas = match (s.width, s.height) {
            (Some(w), Some(h)) if w > 0 && h > 0 => Some(Canvas::exact(w, h)),
            (None, None) => None,
            _ => return Err(bad(op, "invalid raster dimensions")),
        };
        streams.push(StreamInfo {
            kind,
            canvas,
            codec: s
                .codec_name
                .ok_or_else(|| bad(op, "missing stream codec"))?,
            attached_picture: s.disposition.attached_pic != 0,
            start_us: s
                .start_time
                .filter(|s| s != "N/A")
                .map(|s| micros(&s, op))
                .transpose()?,
            duration: positive_time(s.duration, op)?,
            frame_count: optional(s.nb_frames, op, "invalid frame count")?,
            sample_rate_hz: optional(s.sample_rate, op, "invalid sample rate")?,
            channels: s.channels,
        });
    }
    Ok((
        MediaInfo::new(positive_time(raw.format.duration, op)?, streams),
        raw.format.tags.get("major_brand").cloned(),
    ))
}
pub(super) fn check_sdr(transfer: Option<&str>, op: &'static str) -> Result<(), MediaError> {
    if matches!(transfer, Some("smpte2084" | "arib-std-b67")) {
        return Err(super::image::invalid(
            op,
            "layer composition requires SDR video",
        ));
    }
    Ok(())
}
pub(super) async fn clip_info(
    r: &impl Runner,
    path: &Path,
    op: &'static str,
    layers: bool,
) -> Result<MediaInfo, MediaError> {
    Ok(read(r, path, op, tools::VIDEO, layers).await?.0)
}
pub(super) async fn metadata(
    r: &impl Runner,
    path: &Path,
    op: &'static str,
) -> Result<MediaInfo, MediaError> {
    Ok(read(r, path, op, FORMATS, false).await?.0)
}
/// Measure a positive duration using the selected fallback policy.
pub(super) async fn verify(
    r: &impl Runner,
    op: &'static str,
    path: &Path,
    profile: MediaProfile,
) -> Result<(), MediaError> {
    use MediaProfile::*;
    let formats = match profile {
        Audio => AUDIO,
        Image | Png => return super::still_codec::validate(op, path, profile).await,
        Video => tools::VIDEO,
        WavPcm24Stereo48Khz => "wav",
        Mp4H264Aac => "mov",
    };
    let (info, major_brand) = read(r, path, op, formats, false).await?;
    let compatible = match profile {
        WavPcm24Stereo48Khz => {
            info.streams.len() == 1
                && info.audio().is_some_and(|s| {
                    s.codec == "pcm_s24le"
                        && s.sample_rate_hz == Some(48000)
                        && s.channels == Some(2)
                })
        }
        Mp4H264Aac => {
            major_brand
                .as_deref()
                .is_some_and(|brand| brand != "qt  " && !brand.starts_with("3g"))
                && info.streams.len() == 2
                && info.picture().is_some_and(|s| s.codec == "h264")
                && info.audio().is_some_and(|s| s.codec == "aac")
        }
        Audio => info.audio().is_some(),
        Image | Png | Video => info.picture().is_some(),
    };
    if !compatible {
        return Err(
            LocalMediaDiagnostic::new(LocalStage::Verification, LocalIssue::InvalidMedia)
                .error(op, format!("Media does not satisfy {profile:?}")),
        );
    }
    let mut cmd = tools::command(Tool::Ffmpeg);
    tools::input(&mut cmd, formats, path, op)?;
    cmd.args([
        "-map",
        if matches!(profile, Audio | WavPcm24Stereo48Khz) {
            "0:a:0"
        } else {
            "0:V:0"
        },
    ]);
    if profile == Mp4H264Aac {
        cmd.args(["-map", "0:a:0"]);
    }
    cmd.args(["-f", "null", "-"]);
    r.run(op, LocalStage::Verification, Tool::Ffmpeg, cmd, 0)
        .await?;
    Ok(())
}
/// Check that the actual output raster matches the promised dimensions.
pub(super) async fn verify_size(
    r: &impl Runner,
    op: &'static str,
    path: &Path,
    expected: Canvas,
) -> Result<(), MediaError> {
    let actual = metadata(r, path, op)
        .await?
        .picture()
        .and_then(|s| s.canvas)
        .ok_or_else(|| bad(op, "missing output dimensions"))?;
    if actual != expected {
        return Err(LocalMediaDiagnostic::new(
            LocalStage::Verification,
            LocalIssue::SizeMismatch { expected, actual },
        )
        .error(
            op,
            format!("expected {expected:?} raster, found {actual:?}"),
        ));
    }
    Ok(())
}
