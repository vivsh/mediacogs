use super::{
    Execute, MediaProcessor, Request,
    client::private,
    diagnostic::*,
    probe::{MediaInfo, MediaProfile, ProbeMedia, StreamInfo, StreamKind, ValidateMedia, bad},
    tools::{self, Runner},
};
use crate::{Canvas, MediaError};
use serde::Deserialize;
use std::{path::Path, time::Duration};
use tokio::io::AsyncBufReadExt;

pub(super) const AUDIO: &str = "wav,mp3,flac,ogg,mov,aac,aiff,matroska,webm";
const FORMATS: &str = "wav,mp3,flac,ogg,mov,aac,aiff,matroska,webm,png_pipe,jpeg_pipe,webp_pipe";
const TIME_OP: &str = MeasurePictureTiming::OPERATION;
/// Playback span and average interval derived from actual frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PictureTiming {
    /// End of final displayed frame relative to the first.
    pub duration: Duration,
    /// Mean interval between displayed pictures.
    pub average_frame_interval: Duration,
}
/// Duration source selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DurationBasis {
    /// Read container duration.
    Container,
    /// Prefer audio stream duration with container fallback.
    StreamOrContainer,
}
impl Execute<ProbeMedia<'_>> for MediaProcessor {
    async fn execute(&self, req: ProbeMedia<'_>) -> Result<MediaInfo, MediaError> {
        if let Some(info) = super::still_codec::probe(req.input).await? {
            return Ok(info);
        }
        metadata(self, req.input, ProbeMedia::OPERATION).await
    }
}
/// Measures a positive audio duration.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct AudioDuration<'a> {
    /// Local input file.
    pub(super) input: &'a Path,
    /// Duration measurement basis.
    pub(super) basis: DurationBasis,
}
impl<'a> AudioDuration<'a> {
    /// Returns the requested input.
    pub fn input(&self) -> &'a Path {
        self.input
    }
    /// Returns the requested basis.
    pub fn get_basis(&self) -> DurationBasis {
        self.basis
    }

    /// Constructs the required inputs for AudioDuration.
    pub fn new(input: &'a Path) -> Self {
        Self {
            input,
            basis: DurationBasis::Container,
        }
    }
    /// Duration measurement basis.
    #[must_use]
    pub fn basis(mut self, value: DurationBasis) -> Self {
        self.basis = value;
        self
    }
}
impl private::Sealed for AudioDuration<'_> {}
impl Request for AudioDuration<'_> {
    type Output = Duration;
    const OPERATION: &'static str = "audio_duration";
}
impl Execute<AudioDuration<'_>> for MediaProcessor {
    async fn execute(&self, req: AudioDuration<'_>) -> Result<Duration, MediaError> {
        duration(self, req, AudioDuration::OPERATION).await
    }
}
/// Counts decoded samples on the requested clock.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct CountAudioSamples<'a> {
    /// Local input file.
    pub(super) input: &'a Path,
    /// Requested sample clock in Hz.
    pub(super) at_rate_hz: u32,
}
impl<'a> CountAudioSamples<'a> {
    /// Returns the requested input.
    pub fn input(&self) -> &'a Path {
        self.input
    }
    /// Returns the requested at rate hz.
    pub fn at_rate_hz(&self) -> u32 {
        self.at_rate_hz
    }

    /// Constructs the required inputs for CountAudioSamples.
    pub fn new(input: &'a Path, at_rate_hz: u32) -> Self {
        Self { input, at_rate_hz }
    }
}
impl private::Sealed for CountAudioSamples<'_> {}
impl Request for CountAudioSamples<'_> {
    type Output = u64;
    const OPERATION: &'static str = "count_audio_samples";
}
impl Execute<CountAudioSamples<'_>> for MediaProcessor {
    async fn execute(&self, req: CountAudioSamples<'_>) -> Result<u64, MediaError> {
        samples(self, req).await
    }
}
/// Measures the decoded picture timeline.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct MeasurePictureTiming<'a> {
    /// Local input file.
    pub(super) input: &'a Path,
}
impl<'a> MeasurePictureTiming<'a> {
    /// Returns the requested input.
    pub fn input(&self) -> &'a Path {
        self.input
    }

    /// Constructs the required inputs for MeasurePictureTiming.
    pub fn new(input: &'a Path) -> Self {
        Self { input }
    }
}
impl private::Sealed for MeasurePictureTiming<'_> {}
impl Request for MeasurePictureTiming<'_> {
    type Output = PictureTiming;
    const OPERATION: &'static str = "measure_picture_timing";
}
impl Execute<MeasurePictureTiming<'_>> for MediaProcessor {
    async fn execute(&self, req: MeasurePictureTiming<'_>) -> Result<PictureTiming, MediaError> {
        timing(self, req, TIME_OP).await
    }
}
impl Execute<ValidateMedia<'_>> for MediaProcessor {
    async fn execute(&self, req: ValidateMedia<'_>) -> Result<(), MediaError> {
        if matches!(req.expected, MediaProfile::Image)
            && super::lossless_jpeg::normalize(self, req.input.into(), 0, ValidateMedia::OPERATION)
                .await?
                .is_some()
        {
            return Ok(());
        }
        verify(self, ValidateMedia::OPERATION, req.input, req.expected).await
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
pub(super) async fn read(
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
        .run(op, Stage::Probe, Tool::Ffprobe, cmd, 4 * 1024 * 1024)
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
            (Some(w), Some(h)) if w > 0 && h > 0 => Some(Canvas::new(w, h)),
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
pub(super) async fn duration(
    r: &impl Runner,
    req: AudioDuration<'_>,
    op: &'static str,
) -> Result<Duration, MediaError> {
    let (info, _) = read(r, req.input, op, AUDIO, false).await?;
    let audio = info
        .audio()
        .ok_or_else(|| bad(op, "missing audio stream"))?;
    let duration = match req.basis {
        DurationBasis::Container => info.container_duration,
        DurationBasis::StreamOrContainer => audio.duration.or(info.container_duration),
    };
    duration
        .filter(|v| !v.is_zero())
        .ok_or_else(|| bad(op, "missing positive audio duration"))
}
/// Spool frame records to private temporary storage and fold them without retaining the timeline in memory.
async fn frames(
    r: &impl Runner,
    op: &'static str,
    path: &Path,
    stream: &str,
    fields: &str,
    mut visit: impl FnMut(&str) -> Result<(), MediaError> + Send,
) -> Result<(), MediaError> {
    tools::staged(
        op,
        None,
        Stage::Probe,
        "Measurement completed",
        async |temp| {
            let output = temp.join("frames");
            let mut cmd = tools::command(Tool::Ffprobe);
            cmd.args([
                "-select_streams",
                stream,
                "-show_entries",
                fields,
                "-of",
                "compact=p=0:nk=0",
                "-o",
            ])
            .arg(&output);
            tools::input(
                &mut cmd,
                if stream == "a:0" { AUDIO } else { tools::VIDEO },
                path,
                op,
            )?;
            r.run(op, Stage::Probe, Tool::Ffprobe, cmd, 0).await?;
            let file = tokio::fs::File::open(&output)
                .await
                .map_err(|e| io_error(op, Stage::Probe, e))?;
            let mut lines = tokio::io::BufReader::new(file).lines();
            while let Some(line) = lines
                .next_line()
                .await
                .map_err(|e| io_error(op, Stage::Probe, e))?
            {
                if !line.is_empty() {
                    visit(&line)?;
                }
            }
            Ok(())
        },
    )
    .await
}
fn field<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    line.split('|')
        .filter_map(|s| s.split_once('='))
        .find_map(|(k, v)| (k == name && v != "N/A").then_some(v))
}
/// Count decoded audio samples and round once into the requested timebase.
pub(super) async fn samples(
    r: &impl Runner,
    req: CountAudioSamples<'_>,
) -> Result<u64, MediaError> {
    const OP: &str = CountAudioSamples::OPERATION;
    if req.at_rate_hz == 0 {
        return Err(Diagnostic::new(Stage::Validation, Issue::InvalidRequest)
            .error(OP, "sample rate must be positive"));
    }
    let rate = metadata(r, req.input, OP)
        .await?
        .audio()
        .and_then(|s| s.sample_rate_hz)
        .filter(|v| *v > 0)
        .ok_or_else(|| bad(OP, "missing positive sample rate"))?;
    let mut count = 0u64;
    frames(r, OP, req.input, "a:0", "frame=nb_samples", |line| {
        let n = field(line, "nb_samples")
            .and_then(|s| s.parse::<u64>().ok())
            .ok_or_else(|| bad(OP, "missing decoded sample count"))?;
        count = count
            .checked_add(n)
            .ok_or_else(|| bad(OP, "sample count overflow"))?;
        Ok(())
    })
    .await?;
    let n =
        (u128::from(count) * u128::from(req.at_rate_hz) + u128::from(rate / 2)) / u128::from(rate);
    u64::try_from(n)
        .ok()
        .filter(|v| *v > 0)
        .ok_or_else(|| bad(OP, "empty or overflowing sample count"))
}
/// Fold timestamps in display order, using the mean interval when the last frame lacks duration.
pub(super) async fn timing(
    r: &impl Runner,
    req: MeasurePictureTiming<'_>,
    op: &'static str,
) -> Result<PictureTiming, MediaError> {
    let (mut first, mut last, mut tail, mut count) = (None, None, None, 0u64);
    frames(
        r,
        op,
        req.input,
        "V:0",
        "frame=best_effort_timestamp_time,duration_time,pkt_duration_time",
        |line| {
            let t = micros(
                field(line, "best_effort_timestamp_time")
                    .ok_or_else(|| bad(op, "missing picture timestamp"))?,
                op,
            )?;
            if last.is_some_and(|l| l > t) {
                return Err(bad(op, "non-monotonic picture timestamps"));
            }
            first.get_or_insert(t);
            last = Some(t);
            count += 1;
            tail = field(line, "duration_time")
                .or_else(|| field(line, "pkt_duration_time"))
                .map(|s| micros(s, op))
                .transpose()?
                .filter(|v| *v > 0);
            Ok(())
        },
    )
    .await?;
    let span = last
        .zip(first)
        .and_then(|(a, b)| a.checked_sub(b))
        .ok_or_else(|| bad(op, "empty or overflowing picture timeline"))? as u64;
    let interval = if count > 1 {
        ((u128::from(span) + u128::from((count - 1) / 2)) / u128::from(count - 1)) as u64
    } else {
        tail.unwrap_or(0) as u64
    };
    if interval == 0 {
        return Err(bad(op, "missing positive frame interval"));
    }
    let total = span
        .checked_add(tail.map_or(interval, |n| n as u64))
        .ok_or_else(|| bad(op, "picture duration overflow"))?;
    Ok(PictureTiming {
        duration: Duration::from_micros(total),
        average_frame_interval: Duration::from_micros(interval),
    })
}
/// Obtain the selected picture's native clock and its declared endpoint when available.
async fn picture_clock(
    r: &impl Runner,
    op: &'static str,
    path: &Path,
    at: Duration,
) -> Result<(i128, Option<i128>), MediaError> {
    let mut cmd = tools::command(Tool::Ffprobe);
    cmd.args([
        "-select_streams",
        "V:0",
        "-show_entries",
        "stream=time_base,start_pts,duration_ts",
        "-of",
        "compact=p=0:nk=0",
    ]);
    tools::input(&mut cmd, tools::VIDEO, path, op)?;
    let bytes = r.run(op, Stage::Probe, Tool::Ffprobe, cmd, 4096).await?;
    let record = std::str::from_utf8(&bytes)
        .map_err(|_| bad(op, "invalid picture stream record"))?
        .trim();
    let clock = field(record, "time_base")
        .and_then(|s| s.split_once('/'))
        .and_then(|(n, d)| n.parse::<u32>().ok().zip(d.parse::<u32>().ok()))
        .filter(|(n, d)| *n > 0 && *d > 0)
        .ok_or_else(|| bad(op, "missing positive picture time base"))?;
    let ticks = at.as_nanos() * u128::from(clock.1) / (1_000_000_000 * u128::from(clock.0));
    let number = |key| {
        field(record, key)
            .map(str::parse::<i64>)
            .transpose()
            .map_err(|_| bad(op, "invalid picture stream timing"))
    };
    let end = number("start_pts")?
        .zip(number("duration_ts")?)
        .filter(|(_, d)| *d > 0)
        .map(|(start, d)| i128::from(start) + i128::from(d));
    Ok((ticks as i128, end))
}

/// Find the frame displayed at an offset from the first picture, including holds in variable-rate video.
/// Compare integer ticks so an exact frame boundary selects its new frame.
pub(super) async fn frame_at(
    r: &impl Runner,
    op: &'static str,
    path: &Path,
    at: Duration,
) -> Result<u64, MediaError> {
    let (offset, stream_end) = picture_clock(r, op, path, at).await?;
    let (mut first, mut last, mut tail, mut selected, mut count) = (None, None, None, 0, 0u64);
    frames(
        r,
        op,
        path,
        "V:0",
        "frame=best_effort_timestamp,duration,pkt_duration",
        |line| {
            let pts = field(line, "best_effort_timestamp")
                .and_then(|s| s.parse::<i64>().ok())
                .map(i128::from)
                .ok_or_else(|| bad(op, "missing displayed frame timestamp"))?;
            if last.is_some_and(|prev| prev > pts) {
                return Err(bad(op, "non-monotonic picture timestamps"));
            }
            let start = *first.get_or_insert(pts);
            if pts - start <= offset {
                selected = count;
            }
            last = Some(pts);
            tail = field(line, "duration")
                .or_else(|| field(line, "pkt_duration"))
                .map(str::parse::<i64>)
                .transpose()
                .map_err(|_| bad(op, "invalid displayed frame duration"))?
                .filter(|d| *d > 0);
            count += 1;
            Ok(())
        },
    )
    .await?;
    let (start, last) = first
        .zip(last)
        .ok_or_else(|| bad(op, "no displayed video frames"))?;
    let target = start + offset;
    if target > last {
        let end = tail
            .map(|d| last + i128::from(d))
            .into_iter()
            .chain(stream_end)
            .filter(|e| *e > last)
            .min()
            .ok_or_else(|| bad(op, "cannot establish the end of the last displayed frame"))?;
        if target >= end {
            return Err(super::image::invalid(
                op,
                "thumbnail timestamp is outside the displayed picture timeline",
            ));
        }
    }
    Ok(selected)
}

/// Decode required streams, after checking any fixed codec and container constraints.
pub(super) async fn verify(
    r: &impl Runner,
    op: &'static str,
    path: &Path,
    profile: MediaProfile,
) -> Result<(), MediaError> {
    if matches!(profile, MediaProfile::Image | MediaProfile::Png) {
        return super::still_codec::validate(op, path, profile).await;
    }
    verify_container(r, op, path, profile).await.map(drop)
}

/// Validates and decodes one staged container, returning the metadata already read.
pub(super) async fn verify_container(
    r: &impl Runner,
    op: &'static str,
    path: &Path,
    profile: MediaProfile,
) -> Result<MediaInfo, MediaError> {
    use MediaProfile::*;
    let formats = match profile {
        Audio => AUDIO,
        Image | Png => return Err(super::image::invalid(op, "expected a container profile")),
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
        return Err(Diagnostic::new(Stage::Verification, Issue::InvalidMedia)
            .error(op, format!("Media does not satisfy {profile:?}")));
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
    r.run(op, Stage::Verification, Tool::Ffmpeg, cmd, 0).await?;
    Ok(info)
}
/// Check that the actual output raster matches the promised dimensions.
pub(super) fn verify_size(
    info: &MediaInfo,
    op: &'static str,
    expected: Canvas,
) -> Result<(), MediaError> {
    let actual = info
        .picture()
        .and_then(|s| s.canvas)
        .ok_or_else(|| bad(op, "missing output dimensions"))?;
    if actual != expected {
        return Err(Diagnostic::new(
            Stage::Verification,
            Issue::SizeMismatch { expected, actual },
        )
        .error(
            op,
            format!("expected {expected:?} raster, found {actual:?}"),
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/probe_tools.rs"]
mod tests;
