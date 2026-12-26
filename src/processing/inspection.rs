use super::{client::private, image::invalid, tools::Runner, *};
use crate::MediaError;
use std::{ops::Range, path::Path, time::Duration};
/// Loudness measurements. Silence has no finite peak or integrated value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Loudness {
    /// Integrated loudness above the absolute gate, in LUFS.
    pub integrated_lufs: Option<f64>,
    /// True peak in dBTP.
    pub true_peak_db: Option<f64>,
}
/// Report candidate cuts and mean absolute normalized luma changes.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct DetectSceneChanges<'a> {
    /// Local input file.
    pub(super) input: &'a Path,
    /// Positive normalized picture cadence.
    pub(super) fps: u32,
    /// Unit interval, zero to one.
    pub(super) threshold: f32,
}
impl<'a> DetectSceneChanges<'a> {
    /// Returns the requested input.
    pub fn input(&self) -> &'a Path {
        self.input
    }
    /// Returns the requested fps.
    pub fn fps(&self) -> u32 {
        self.fps
    }
    /// Returns the requested threshold.
    pub fn threshold(&self) -> f32 {
        self.threshold
    }

    /// Report candidate cuts and mean absolute normalized luma changes.
    pub fn new(input: &'a Path, fps: u32, threshold: f32) -> Self {
        Self {
            input,
            fps,
            threshold,
        }
    }
}
impl private::Sealed for DetectSceneChanges<'_> {}
impl Request for DetectSceneChanges<'_> {
    type Output = Vec<SceneChange>;
    const OPERATION: &'static str = "detect_scene_changes";
}
impl Execute<DetectSceneChanges<'_>> for MediaProcessor {
    async fn execute(&self, r: DetectSceneChanges<'_>) -> Result<Vec<SceneChange>, MediaError> {
        let op = DetectSceneChanges::OPERATION;
        threshold(op, r.threshold)?;
        let (_, changes) = pictures(self, r.input, r.fps, (false, true), op).await?;
        Ok(scenes(&changes, r.threshold))
    }
}
/// Find runs with mean luma below or equal to the normalized threshold.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct DetectBlackFrames<'a> {
    /// Local input file.
    pub(super) input: &'a Path,
    /// Positive normalized picture cadence.
    pub(super) fps: u32,
    /// Unit interval, zero to one.
    pub(super) threshold: f32,
    /// Minimum positive run in frames.
    pub(super) min_frames: u32,
}
impl<'a> DetectBlackFrames<'a> {
    /// Returns the requested input.
    pub fn input(&self) -> &'a Path {
        self.input
    }
    /// Returns the requested fps.
    pub fn fps(&self) -> u32 {
        self.fps
    }
    /// Returns the requested threshold.
    pub fn threshold(&self) -> f32 {
        self.threshold
    }
    /// Returns the requested min frames.
    pub fn min_frames(&self) -> u32 {
        self.min_frames
    }

    /// Find runs with mean luma below or equal to the normalized threshold.
    pub fn new(input: &'a Path, fps: u32, threshold: f32, min_frames: u32) -> Self {
        Self {
            input,
            fps,
            threshold,
            min_frames,
        }
    }
}
impl private::Sealed for DetectBlackFrames<'_> {}
impl Request for DetectBlackFrames<'_> {
    type Output = Vec<Range<u32>>;
    const OPERATION: &'static str = "detect_black_frames";
}
impl Execute<DetectBlackFrames<'_>> for MediaProcessor {
    async fn execute(&self, r: DetectBlackFrames<'_>) -> Result<Vec<Range<u32>>, MediaError> {
        let op = DetectBlackFrames::OPERATION;
        picture_run_options(op, r.threshold, r.min_frames, 1)?;
        let (means, _) = pictures(self, r.input, r.fps, (true, false), op).await?;
        black(op, &means, r.threshold, r.min_frames)
    }
}
/// Find runs of consecutive low-change frames, including the first matching neighbor.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct DetectFrozenFrames<'a> {
    /// Local input file.
    pub(super) input: &'a Path,
    /// Positive normalized picture cadence.
    pub(super) fps: u32,
    /// Unit interval, zero to one.
    pub(super) threshold: f32,
    /// Minimum positive run in frames.
    pub(super) min_frames: u32,
}
impl<'a> DetectFrozenFrames<'a> {
    /// Returns the requested input.
    pub fn input(&self) -> &'a Path {
        self.input
    }
    /// Returns the requested fps.
    pub fn fps(&self) -> u32 {
        self.fps
    }
    /// Returns the requested threshold.
    pub fn threshold(&self) -> f32 {
        self.threshold
    }
    /// Returns the requested min frames.
    pub fn min_frames(&self) -> u32 {
        self.min_frames
    }

    /// Find runs of consecutive low-change frames, including the first matching neighbor.
    pub fn new(input: &'a Path, fps: u32, threshold: f32, min_frames: u32) -> Self {
        Self {
            input,
            fps,
            threshold,
            min_frames,
        }
    }
}
impl private::Sealed for DetectFrozenFrames<'_> {}
impl Request for DetectFrozenFrames<'_> {
    type Output = Vec<Range<u32>>;
    const OPERATION: &'static str = "detect_frozen_frames";
}
impl Execute<DetectFrozenFrames<'_>> for MediaProcessor {
    async fn execute(&self, r: DetectFrozenFrames<'_>) -> Result<Vec<Range<u32>>, MediaError> {
        let op = DetectFrozenFrames::OPERATION;
        picture_run_options(op, r.threshold, r.min_frames, 2)?;
        let (_, changes) = pictures(self, r.input, r.fps, (false, true), op).await?;
        frozen(op, &changes, r.threshold, r.min_frames)
    }
}
/// Average absolute luma changes by presentation interval, starting at zero.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct MeasureMotion<'a> {
    /// Local input file.
    pub(super) input: &'a Path,
    /// Positive normalized picture cadence.
    pub(super) fps: u32,
    /// Positive bin count, at most 65536.
    pub(super) buckets: usize,
}
impl<'a> MeasureMotion<'a> {
    /// Returns the requested input.
    pub fn input(&self) -> &'a Path {
        self.input
    }
    /// Returns the requested fps.
    pub fn fps(&self) -> u32 {
        self.fps
    }
    /// Returns the requested buckets.
    pub fn buckets(&self) -> usize {
        self.buckets
    }

    /// Average absolute luma changes by presentation interval, starting at zero.
    pub fn new(input: &'a Path, fps: u32, buckets: usize) -> Self {
        Self {
            input,
            fps,
            buckets,
        }
    }
}
impl private::Sealed for MeasureMotion<'_> {}
impl Request for MeasureMotion<'_> {
    type Output = Vec<f32>;
    const OPERATION: &'static str = "measure_motion";
}
impl Execute<MeasureMotion<'_>> for MediaProcessor {
    async fn execute(&self, r: MeasureMotion<'_>) -> Result<Vec<f32>, MediaError> {
        let op = MeasureMotion::OPERATION;
        validate_bucket_count(op, r.buckets)?;
        let (_, changes) = pictures(self, r.input, r.fps, (false, true), op).await?;
        motion_bins(op, &changes, r.buckets)
    }
}
/// Find sample intervals at or below a dBFS threshold on the stereo 48 kHz clock.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct DetectSilence<'a> {
    /// Local input file.
    pub(super) input: &'a Path,
    /// Finite dBFS, -96 through zero.
    pub(super) threshold_db: f32,
    /// Minimum duration of silence.
    pub(super) min_duration: Duration,
}
impl<'a> DetectSilence<'a> {
    /// Returns the requested input.
    pub fn input(&self) -> &'a Path {
        self.input
    }
    /// Returns the requested threshold db.
    pub fn threshold_db(&self) -> f32 {
        self.threshold_db
    }
    /// Returns the requested min duration.
    pub fn min_duration(&self) -> Duration {
        self.min_duration
    }

    /// Find sample intervals at or below a dBFS threshold on the stereo 48 kHz clock.
    pub fn new(input: &'a Path, threshold_db: f32, min_duration: Duration) -> Self {
        Self {
            input,
            threshold_db,
            min_duration,
        }
    }
}
impl private::Sealed for DetectSilence<'_> {}
impl Request for DetectSilence<'_> {
    type Output = Vec<Range<u64>>;
    const OPERATION: &'static str = "detect_silence";
}
impl Execute<DetectSilence<'_>> for MediaProcessor {
    async fn execute(&self, r: DetectSilence<'_>) -> Result<Vec<Range<u64>>, MediaError> {
        let op = DetectSilence::OPERATION;
        let (level, min) = silence_options(op, r.threshold_db, r.min_duration)?;
        let bytes = pcm(self, r.input, op).await?;
        work(op, move || silence_runs(op, &bytes, level, min)).await
    }
}
/// Return minimum and maximum sample across both channels for each time bin.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct AudioWaveform<'a> {
    /// Local input file.
    pub(super) input: &'a Path,
    /// Positive bin count, at most 65536.
    pub(super) buckets: usize,
}
impl<'a> AudioWaveform<'a> {
    /// Returns the requested input.
    pub fn input(&self) -> &'a Path {
        self.input
    }
    /// Returns the requested buckets.
    pub fn buckets(&self) -> usize {
        self.buckets
    }

    /// Return minimum and maximum sample across both channels for each time bin.
    pub fn new(input: &'a Path, buckets: usize) -> Self {
        Self { input, buckets }
    }
}
impl private::Sealed for AudioWaveform<'_> {}
impl Request for AudioWaveform<'_> {
    type Output = Vec<WaveformBin>;
    const OPERATION: &'static str = "audio_waveform";
}
impl Execute<AudioWaveform<'_>> for MediaProcessor {
    async fn execute(&self, r: AudioWaveform<'_>) -> Result<Vec<WaveformBin>, MediaError> {
        let op = AudioWaveform::OPERATION;
        validate_bucket_count(op, r.buckets)?;
        let bytes = pcm(self, r.input, op).await?;
        work(op, move || waveform(op, &bytes, r.buckets)).await
    }
}
/// Measure integrated loudness and true peak for stereo playback.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct MeasureLoudness<'a> {
    /// Local input file.
    pub(super) input: &'a Path,
}
impl<'a> MeasureLoudness<'a> {
    /// Returns the requested input.
    pub fn input(&self) -> &'a Path {
        self.input
    }

    /// Measure integrated loudness and true peak for stereo playback.
    pub fn new(input: &'a Path) -> Self {
        Self { input }
    }
}
impl private::Sealed for MeasureLoudness<'_> {}
impl Request for MeasureLoudness<'_> {
    type Output = Loudness;
    const OPERATION: &'static str = "measure_loudness";
}
impl Execute<MeasureLoudness<'_>> for MediaProcessor {
    async fn execute(&self, r: MeasureLoudness<'_>) -> Result<Loudness, MediaError> {
        loudness(self, r.input, MeasureLoudness::OPERATION).await
    }
}

/// A candidate cut on the normalized picture clock.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SceneChange {
    /// Zero-based frame of the first picture after the change.
    pub frame: u32,
    /// Mean absolute luma change from zero through one.
    pub score: f32,
}
/// Normalized signed extrema across both channels of one time bin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WaveformBin {
    /// Minimum sample.
    pub min: f32,
    /// Maximum sample.
    pub max: f32,
}
/// Picture observations from one normalized decode.
#[derive(Debug, Clone, PartialEq)]
pub struct VideoReport {
    /// Cadence of the reported picture clock.
    pub fps: u32,
    /// Candidate cuts, when requested.
    pub scene_changes: Option<Vec<SceneChange>>,
    /// Half-open ranges of dark frames, when requested.
    pub black_frames: Option<Vec<Range<u32>>>,
    /// Half-open ranges of stationary frames, when requested.
    pub frozen_frames: Option<Vec<Range<u32>>>,
    /// Mean change per bin, when requested.
    pub motion: Option<Vec<f32>>,
}
/// Sound observations from one PCM pass with optional independent loudness metering.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioReport {
    /// Per-bin extrema, when requested.
    pub waveform: Option<Vec<WaveformBin>>,
    /// Half-open 48 kHz stereo sample intervals, when requested.
    pub silence: Option<Vec<Range<u64>>>,
    /// Integrated loudness and true peak, when requested.
    pub loudness: Option<Loudness>,
}
/// Requests only the selected observations for a picture stream.
#[derive(Debug, Clone)]
pub struct InspectVideo<'a> {
    input: &'a Path,
    fps: u32,
    scene_changes: Option<f32>,
    black_frames: Option<(f32, u32)>,
    frozen_frames: Option<(f32, u32)>,
    motion: Option<usize>,
}
impl<'a> InspectVideo<'a> {
    /// Starts at 24 fps. At least one observation must be selected.
    pub fn new(input: &'a (impl AsRef<Path> + ?Sized)) -> Self {
        Self {
            input: input.as_ref(),
            fps: 24,
            scene_changes: None,
            black_frames: None,
            frozen_frames: None,
            motion: None,
        }
    }
    /// Sets the normalized cadence within 1–1000 fps.
    #[must_use]
    pub fn fps(mut self, value: u32) -> Self {
        self.fps = value;
        self
    }
    /// Selects cuts at or above a normalized threshold.
    #[must_use]
    pub fn scene_changes(mut self, threshold: f32) -> Self {
        self.scene_changes = Some(threshold);
        self
    }
    /// Selects sufficiently long runs at or below a luma threshold.
    #[must_use]
    pub fn black_frames(mut self, threshold: f32, min_frames: u32) -> Self {
        self.black_frames = Some((threshold, min_frames));
        self
    }
    /// Selects sufficiently long runs of low frame-to-frame change.
    #[must_use]
    pub fn frozen_frames(mut self, threshold: f32, min_frames: u32) -> Self {
        self.frozen_frames = Some((threshold, min_frames));
        self
    }
    /// Selects mean absolute frame change per bin.
    #[must_use]
    pub fn motion(mut self, buckets: usize) -> Self {
        self.motion = Some(buckets);
        self
    }
    /// Returns the source path.
    pub fn input(&self) -> &'a Path {
        self.input
    }
    /// Returns the configured cadence.
    pub fn get_fps(&self) -> u32 {
        self.fps
    }
    /// Returns the optional cut threshold.
    pub fn get_scene_changes(&self) -> Option<f32> {
        self.scene_changes
    }
    /// Returns the optional black threshold and minimum frames.
    pub fn get_black_frames(&self) -> Option<(f32, u32)> {
        self.black_frames
    }
    /// Returns the optional frozen threshold and minimum frames.
    pub fn get_frozen_frames(&self) -> Option<(f32, u32)> {
        self.frozen_frames
    }
    /// Returns the optional number of motion bins.
    pub fn get_motion(&self) -> Option<usize> {
        self.motion
    }
}
impl private::Sealed for InspectVideo<'_> {}
impl Request for InspectVideo<'_> {
    type Output = VideoReport;
    const OPERATION: &'static str = "inspect_video";
}
impl Execute<InspectVideo<'_>> for MediaProcessor {
    async fn execute(&self, req: InspectVideo<'_>) -> Result<VideoReport, MediaError> {
        let op = InspectVideo::OPERATION;
        let needs = (
            req.black_frames.is_some(),
            req.scene_changes.is_some() || req.frozen_frames.is_some() || req.motion.is_some(),
        );
        if needs == (false, false) {
            return Err(invalid(op, "select at least one picture observation"));
        }
        if let Some(t) = req.scene_changes {
            threshold(op, t)?;
        }
        if let Some((t, n)) = req.black_frames {
            picture_run_options(op, t, n, 1)?;
        }
        if let Some((t, n)) = req.frozen_frames {
            picture_run_options(op, t, n, 2)?;
        }
        if let Some(n) = req.motion {
            validate_bucket_count(op, n)?;
        }
        let (means, changes) = pictures(self, req.input, req.fps, needs, op).await?;
        Ok(VideoReport {
            fps: req.fps,
            scene_changes: req.scene_changes.map(|t| scenes(&changes, t)),
            black_frames: req
                .black_frames
                .map(|(t, n)| black(op, &means, t, n))
                .transpose()?,
            frozen_frames: req
                .frozen_frames
                .map(|(t, n)| frozen(op, &changes, t, n))
                .transpose()?,
            motion: req
                .motion
                .map(|n| motion_bins(op, &changes, n))
                .transpose()?,
        })
    }
}

/// Requests only the selected observations for an audio stream.
#[derive(Debug, Clone)]
pub struct InspectAudio<'a> {
    input: &'a Path,
    waveform: Option<usize>,
    silence: Option<(f32, Duration)>,
    loudness: bool,
}
impl<'a> InspectAudio<'a> {
    /// Starts an inspection. At least one observation must be selected.
    pub fn new(input: &'a (impl AsRef<Path> + ?Sized)) -> Self {
        Self {
            input: input.as_ref(),
            waveform: None,
            silence: None,
            loudness: false,
        }
    }
    /// Selects signed extrema for the requested number of time bins.
    #[must_use]
    pub fn waveform(mut self, buckets: usize) -> Self {
        self.waveform = Some(buckets);
        self
    }
    /// Selects quiet intervals at or below the given dBFS threshold.
    #[must_use]
    pub fn silence(mut self, threshold_db: f32, min: Duration) -> Self {
        self.silence = Some((threshold_db, min));
        self
    }
    /// Selects integrated loudness and true peak.
    #[must_use]
    pub fn loudness(mut self) -> Self {
        self.loudness = true;
        self
    }
    /// Returns the source path.
    pub fn input(&self) -> &'a Path {
        self.input
    }
    /// Returns the optional waveform bin count.
    pub fn get_waveform(&self) -> Option<usize> {
        self.waveform
    }
    /// Returns the optional silence threshold and minimum duration.
    pub fn get_silence(&self) -> Option<(f32, Duration)> {
        self.silence
    }
    /// Reports whether loudness was requested.
    pub fn get_loudness(&self) -> bool {
        self.loudness
    }
}
impl private::Sealed for InspectAudio<'_> {}
impl Request for InspectAudio<'_> {
    type Output = AudioReport;
    const OPERATION: &'static str = "inspect_audio";
}
impl Execute<InspectAudio<'_>> for MediaProcessor {
    async fn execute(&self, req: InspectAudio<'_>) -> Result<AudioReport, MediaError> {
        let op = InspectAudio::OPERATION;
        let silence = req
            .silence
            .map(|(t, n)| silence_options(op, t, n))
            .transpose()?;
        if let Some(n) = req.waveform {
            validate_bucket_count(op, n)?;
        }
        if silence.is_none() && req.waveform.is_none() && !req.loudness {
            return Err(invalid(op, "select at least one audio observation"));
        }
        let (waveform, silence) = if req.waveform.is_some() || silence.is_some() {
            let bytes = pcm(self, req.input, op).await?;
            work(op, move || {
                Ok((
                    req.waveform.map(|n| waveform(op, &bytes, n)).transpose()?,
                    silence
                        .map(|(t, n)| silence_runs(op, &bytes, t, n))
                        .transpose()?,
                ))
            })
            .await?
        } else {
            (None, None)
        };
        let loudness = if req.loudness {
            Some(loudness(self, req.input, op).await?)
        } else {
            None
        };
        Ok(AudioReport {
            waveform,
            silence,
            loudness,
        })
    }
}

fn picture_run_options(
    op: &'static str,
    cutoff: f32,
    min_frames: u32,
    at_least: u32,
) -> Result<(), MediaError> {
    threshold(op, cutoff)?;
    if min_frames < at_least {
        return Err(invalid(op, "minimum run is too short"));
    }
    Ok(())
}
fn scenes(changes: &[f32], threshold: f32) -> Vec<SceneChange> {
    changes
        .iter()
        .copied()
        .enumerate()
        .skip(1)
        .filter(|&(_, x)| x >= threshold)
        .map(|(i, score)| SceneChange {
            frame: i as u32,
            score,
        })
        .collect()
}
fn black(
    op: &'static str,
    means: &[f32],
    threshold: f32,
    min_frames: u32,
) -> Result<Vec<Range<u32>>, MediaError> {
    runs(op, means.iter().map(|&m| m <= threshold), min_frames)
}
fn frozen(
    op: &'static str,
    changes: &[f32],
    threshold: f32,
    min_frames: u32,
) -> Result<Vec<Range<u32>>, MediaError> {
    let mut regions = runs(
        op,
        changes.iter().skip(1).map(|&v| v <= threshold),
        min_frames - 1,
    )?;
    for range in &mut regions {
        range.end += 1;
    }
    Ok(regions)
}
fn motion_bins(op: &'static str, changes: &[f32], buckets: usize) -> Result<Vec<f32>, MediaError> {
    bins(op, changes.len(), buckets, |range| {
        let n = range.len() as f32;
        changes[range].iter().sum::<f32>() / n
    })
}
fn silence_options(op: &'static str, db: f32, min: Duration) -> Result<(f32, u32), MediaError> {
    let samples = AudioTime::from(min).resolve(op)?;
    if samples == 0 || !(-96.0..=0.).contains(&db) {
        return Err(invalid(op, "invalid silence duration or threshold"));
    }
    Ok((
        10f32.powf(db / 20.),
        samples.min(u64::from(u32::MAX)) as u32,
    ))
}
fn silence_runs(
    op: &'static str,
    bytes: &[u8],
    level: f32,
    min: u32,
) -> Result<Vec<Range<u64>>, MediaError> {
    let intervals = runs(
        op,
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|pair| amplitude(pair).abs().max(amplitude(&pair[2..]).abs()) <= level),
        min,
    )?;
    Ok(intervals
        .into_iter()
        .map(|s| u64::from(s.start)..u64::from(s.end))
        .collect())
}
fn waveform(
    op: &'static str,
    bytes: &[u8],
    buckets: usize,
) -> Result<Vec<WaveformBin>, MediaError> {
    bins(op, bytes.len() / 4, buckets, |range| {
        let (min, max) = bytes[range.start * 4..range.end * 4]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| amplitude(b))
            .fold((1f32, -1f32), |(lo, hi), v| (lo.min(v), hi.max(v)));
        WaveformBin { min, max }
    })
}
async fn loudness(r: &impl Runner, input: &Path, op: &'static str) -> Result<Loudness, MediaError> {
    let mut cmd = tools::command(Tool::Ffmpeg);
    tools::input(&mut cmd, probe::AUDIO, input, op)?;
    cmd.args(["-map","0:a:0","-af","aresample=48000,aformat=channel_layouts=stereo,ebur128=metadata=1:peak=true,ametadata=print:file=-","-f","null","-"]);
    let out = r
        .run(op, Stage::Probe, Tool::Ffmpeg, cmd, 16 * 1024 * 1024)
        .await?;
    read_loudness(&out, op)
}

fn read_loudness(bytes: &[u8], op: &'static str) -> Result<Loudness, MediaError> {
    let s = std::str::from_utf8(bytes).map_err(|_| probe::bad(op, "invalid audio measurements"))?;
    let field = |key: &str| -> Result<f64, MediaError> {
        let v = s
            .lines()
            .rev()
            .find_map(|l| l.strip_prefix(key))
            .ok_or_else(|| probe::bad(op, "missing loudness evidence"))?;
        let n = v
            .parse::<f64>()
            .map_err(|_| probe::bad(op, "invalid loudness evidence"))?;
        if !n.is_finite() {
            return Err(probe::bad(op, "nonfinite audio measurement"));
        }
        Ok(n)
    };
    let integrated = field("lavfi.r128.I=")?;
    let peak = field("lavfi.r128.true_peak=")?;
    Ok(Loudness {
        integrated_lufs: (integrated > -70.).then_some(integrated),
        true_peak_db: (peak > 0.).then(|| 20. * peak.log10()),
    })
}
fn threshold(op: &'static str, value: f32) -> Result<(), MediaError> {
    if !(0.0..=1.).contains(&value) {
        return Err(invalid(op, "expected a normalized threshold"));
    }
    Ok(())
}
async fn work<T: Send + 'static>(
    op: &'static str,
    f: impl FnOnce() -> Result<T, MediaError> + Send + 'static,
) -> Result<T, MediaError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| diagnostic::io_error(op, Stage::Probe, std::io::Error::other(e)))?
}
fn validate_bucket_count(op: &'static str, count: usize) -> Result<(), MediaError> {
    if !(1..=65536).contains(&count) {
        return Err(invalid(op, "invalid bucket count"));
    }
    Ok(())
}
fn bins<T>(
    op: &'static str,
    n: usize,
    count: usize,
    f: impl Fn(Range<usize>) -> T,
) -> Result<Vec<T>, MediaError> {
    if count > n {
        return Err(invalid(op, "invalid bucket count"));
    }
    let edge = |i: usize| (i as u64 * n as u64 / count as u64) as usize;
    Ok((0..count).map(|i| f(edge(i)..edge(i + 1))).collect())
}
fn runs(
    op: &'static str,
    flags: impl Iterator<Item = bool>,
    min: u32,
) -> Result<Vec<Range<u32>>, MediaError> {
    if min == 0 {
        return Err(invalid(op, "expected a positive minimum length"));
    }
    let mut result = Vec::new();
    let mut start = 0;
    for (i, yes) in flags.chain([false]).enumerate() {
        if !yes {
            let i = i as u32;
            if i - start >= min {
                if result.len() >= 65536 {
                    return Err(Diagnostic::new(Stage::Probe, Issue::OutputLimit)
                        .error(op, "too many matching intervals"));
                }
                result.push(start..i)
            }
            start = i + 1
        }
    }
    Ok(result)
}
async fn pictures(
    r: &impl Runner,
    p: &Path,
    fps: u32,
    (need_mean, need_delta): (bool, bool),
    op: &'static str,
) -> Result<(Vec<f32>, Vec<f32>), MediaError> {
    if fps == 0 || fps > 1000 {
        return Err(invalid(op, "analysis cadence must be 1 to 1000 fps"));
    }
    let mut cmd = tools::command(Tool::Ffmpeg);
    tools::input(&mut cmd, tools::VIDEO, p, op)?;
    cmd.args([
        "-map",
        "0:V:0",
        "-vf",
        &format!("setpts=PTS-STARTPTS,fps={fps},scale=32:18:flags=area,format=gray"),
        "-frames:v",
        "65537",
        "-f",
        "rawvideo",
        "-",
    ]);
    let bytes = r
        .run(op, Stage::Probe, Tool::Ffmpeg, cmd, 65536 * 576)
        .await?;
    work(op, move || {
        let (frames, tail) = bytes.as_chunks::<576>();
        if !tail.is_empty() || frames.is_empty() {
            return Err(probe::bad(op, "incomplete analysis frames"));
        }
        let mut means = Vec::new();
        let mut delta = Vec::new();
        let mut prev = &frames[0];
        if need_mean {
            means.reserve_exact(frames.len());
        }
        if need_delta {
            delta.reserve_exact(frames.len());
        }
        for f in frames {
            if need_mean {
                means.push(f.iter().map(|&v| v as u32).sum::<u32>() as f32 / (576. * 255.));
            }
            if need_delta {
                delta.push(
                    f.iter()
                        .zip(prev)
                        .map(|(&x, &y)| x.abs_diff(y) as u32)
                        .sum::<u32>() as f32
                        / (576. * 255.),
                );
                prev = f;
            }
        }
        Ok((means, delta))
    })
    .await
}
fn amplitude(b: &[u8]) -> f32 {
    i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.
}
async fn pcm(r: &impl Runner, p: &Path, op: &'static str) -> Result<Vec<u8>, MediaError> {
    let mut cmd = tools::command(Tool::Ffmpeg);
    tools::input(&mut cmd, probe::AUDIO, p, op)?;
    cmd.args([
        "-map",
        "0:a:0",
        "-af",
        "aresample=48000,aformat=channel_layouts=stereo,atrim=end_sample=14400001",
        "-f",
        "s16le",
        "-",
    ]);
    let out = r
        .run(op, Stage::Probe, Tool::Ffmpeg, cmd, 14400000 * 4)
        .await?;
    if out.is_empty() || out.len() % 4 != 0 {
        return Err(probe::bad(op, "incomplete audio samples"));
    }
    Ok(out)
}
