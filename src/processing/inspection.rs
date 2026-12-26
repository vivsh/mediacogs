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
    pub input: &'a Path,
    /// Positive normalized picture cadence.
    pub fps: u32,
    /// Unit interval, zero to one.
    pub threshold: f32,
}
impl<'a> DetectSceneChanges<'a> {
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
impl LocalRequest for DetectSceneChanges<'_> {
    type Output = Vec<(u32, f32)>;
}
impl ExecuteLocal<DetectSceneChanges<'_>> for MediaProcessor {
    async fn execute(&self, r: DetectSceneChanges<'_>) -> Result<Vec<(u32, f32)>, MediaError> {
        const OP: &str = "scene_changes";
        threshold(OP, r.threshold)?;
        let (_, changes) = pictures(self, r.input, r.fps, OP).await?;
        Ok(changes
            .into_iter()
            .enumerate()
            .skip(1)
            .filter(|(_, x)| *x >= r.threshold)
            .map(|(i, x)| (i as u32, x))
            .collect())
    }
}
/// Find runs with mean luma below or equal to the normalized threshold.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct DetectBlackFrames<'a> {
    /// Local input file.
    pub input: &'a Path,
    /// Positive normalized picture cadence.
    pub fps: u32,
    /// Unit interval, zero to one.
    pub threshold: f32,
    /// Minimum positive run in frames.
    pub min_frames: u32,
}
impl<'a> DetectBlackFrames<'a> {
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
impl LocalRequest for DetectBlackFrames<'_> {
    type Output = Vec<Range<u32>>;
}
impl ExecuteLocal<DetectBlackFrames<'_>> for MediaProcessor {
    async fn execute(&self, r: DetectBlackFrames<'_>) -> Result<Vec<Range<u32>>, MediaError> {
        const OP: &str = "black_frames";
        threshold(OP, r.threshold)?;
        let (means, _) = pictures(self, r.input, r.fps, OP).await?;
        runs(OP, means.iter().map(|&m| m <= r.threshold), r.min_frames)
    }
}
/// Find runs of consecutive low-change frames, including the first matching neighbor.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct DetectFrozenFrames<'a> {
    /// Local input file.
    pub input: &'a Path,
    /// Positive normalized picture cadence.
    pub fps: u32,
    /// Unit interval, zero to one.
    pub threshold: f32,
    /// Minimum positive run in frames.
    pub min_frames: u32,
}
impl<'a> DetectFrozenFrames<'a> {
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
impl LocalRequest for DetectFrozenFrames<'_> {
    type Output = Vec<Range<u32>>;
}
impl ExecuteLocal<DetectFrozenFrames<'_>> for MediaProcessor {
    async fn execute(&self, r: DetectFrozenFrames<'_>) -> Result<Vec<Range<u32>>, MediaError> {
        const OP: &str = "frozen_frames";
        threshold(OP, r.threshold)?;
        let (_, changes) = pictures(self, r.input, r.fps, OP).await?;
        if r.min_frames < 2 {
            return Err(invalid(OP, "freeze detection requires at least two frames"));
        }
        let mut regions = runs(
            OP,
            changes.iter().skip(1).map(|&v| v <= r.threshold),
            r.min_frames - 1,
        )?;
        for range in &mut regions {
            range.end += 1
        }
        Ok(regions)
    }
}
/// Average absolute luma changes by presentation interval, starting at zero.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct MeasureMotion<'a> {
    /// Local input file.
    pub input: &'a Path,
    /// Positive normalized picture cadence.
    pub fps: u32,
    /// Positive bin count, at most 65536.
    pub buckets: usize,
}
impl<'a> MeasureMotion<'a> {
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
impl LocalRequest for MeasureMotion<'_> {
    type Output = Vec<f32>;
}
impl ExecuteLocal<MeasureMotion<'_>> for MediaProcessor {
    async fn execute(&self, r: MeasureMotion<'_>) -> Result<Vec<f32>, MediaError> {
        const OP: &str = "motion";
        let (_, changes) = pictures(self, r.input, r.fps, OP).await?;
        bins(OP, changes.len(), r.buckets, |range| {
            changes[range.clone()].iter().sum::<f32>() / range.len() as f32
        })
    }
}
/// Find sample intervals at or below a dBFS threshold on the stereo 48 kHz clock.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct DetectSilence<'a> {
    /// Local input file.
    pub input: &'a Path,
    /// Finite dBFS, -96 through zero.
    pub threshold_db: f32,
    /// Minimum duration of silence.
    pub min_duration: Duration,
}
impl<'a> DetectSilence<'a> {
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
impl LocalRequest for DetectSilence<'_> {
    type Output = Vec<Range<u64>>;
}
impl ExecuteLocal<DetectSilence<'_>> for MediaProcessor {
    async fn execute(&self, r: DetectSilence<'_>) -> Result<Vec<Range<u64>>, MediaError> {
        const OP: &str = "silence";
        let min = AudioTime::from(r.min_duration).resolve(OP)?;
        if min == 0 || !(-96.0..=0.).contains(&r.threshold_db) {
            return Err(invalid(OP, "invalid silence duration or threshold"));
        }
        let bytes = pcm(self, r.input, OP).await?;
        let level = 10f32.powf(r.threshold_db / 20.);
        work(OP, move || {
            let intervals =
                runs(
                    OP,
                    bytes.as_chunks::<4>().0.iter().map(|pair| {
                        amplitude(pair).abs().max(amplitude(&pair[2..]).abs()) <= level
                    }),
                    min.min(u32::MAX as u64) as u32,
                )?;
            Ok(intervals
                .into_iter()
                .map(|s| u64::from(s.start)..u64::from(s.end))
                .collect())
        })
        .await
    }
}
/// Return minimum and maximum sample across both channels for each time bin.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct AudioWaveform<'a> {
    /// Local input file.
    pub input: &'a Path,
    /// Positive bin count, at most 65536.
    pub buckets: usize,
}
impl<'a> AudioWaveform<'a> {
    /// Return minimum and maximum sample across both channels for each time bin.
    pub fn new(input: &'a Path, buckets: usize) -> Self {
        Self { input, buckets }
    }
}
impl private::Sealed for AudioWaveform<'_> {}
impl LocalRequest for AudioWaveform<'_> {
    type Output = Vec<(f32, f32)>;
}
impl ExecuteLocal<AudioWaveform<'_>> for MediaProcessor {
    async fn execute(&self, r: AudioWaveform<'_>) -> Result<Vec<(f32, f32)>, MediaError> {
        const OP: &str = "waveform";
        let bytes = pcm(self, r.input, OP).await?;
        work(OP, move || {
            bins(OP, bytes.len() / 4, r.buckets, |range| {
                bytes[range.start * 4..range.end * 4]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|b| amplitude(b))
                    .fold((1f32, -1f32), |(lo, hi), v| (lo.min(v), hi.max(v)))
            })
        })
        .await
    }
}
/// Measure integrated loudness and true peak for stereo playback.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct MeasureLoudness<'a> {
    /// Local input file.
    pub input: &'a Path,
}
impl<'a> MeasureLoudness<'a> {
    /// Measure integrated loudness and true peak for stereo playback.
    pub fn new(input: &'a Path) -> Self {
        Self { input }
    }
}
impl private::Sealed for MeasureLoudness<'_> {}
impl LocalRequest for MeasureLoudness<'_> {
    type Output = Loudness;
}
impl ExecuteLocal<MeasureLoudness<'_>> for MediaProcessor {
    async fn execute(&self, r: MeasureLoudness<'_>) -> Result<Loudness, MediaError> {
        const OP: &str = "loudness";
        let mut cmd = tools::command(Tool::Ffmpeg);
        tools::input(&mut cmd, probe::AUDIO, r.input, OP)?;
        cmd.args(["-map","0:a:0","-af","aresample=48000,aformat=channel_layouts=stereo,ebur128=metadata=1:peak=true,ametadata=print:file=-","-f","null","-"]);
        let out = self
            .run(OP, LocalStage::Probe, Tool::Ffmpeg, cmd, 16 * 1024 * 1024)
            .await?;
        read_loudness(&out, OP)
    }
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
        .map_err(|e| diagnostic::io_error(op, LocalStage::Probe, std::io::Error::other(e)))?
}
fn bins<T>(
    op: &'static str,
    n: usize,
    count: usize,
    f: impl Fn(Range<usize>) -> T,
) -> Result<Vec<T>, MediaError> {
    if count == 0 || count > 65536 || count > n {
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
                    return Err(LocalMediaDiagnostic::new(
                        LocalStage::Probe,
                        LocalIssue::OutputLimit,
                    )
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
        .run(op, LocalStage::Probe, Tool::Ffmpeg, cmd, 65536 * 576)
        .await?;
    work(op, move || {
        let (frames, tail) = bytes.as_chunks::<576>();
        if !tail.is_empty() || frames.is_empty() {
            return Err(probe::bad(op, "incomplete analysis frames"));
        }
        let mut means = Vec::with_capacity(frames.len());
        let mut delta = Vec::with_capacity(frames.len());
        let mut prev = &frames[0];
        for f in frames {
            means.push(f.iter().map(|&v| v as u32).sum::<u32>() as f32 / (576. * 255.));
            delta.push(
                f.iter()
                    .zip(prev)
                    .map(|(&x, &y)| x.abs_diff(y) as u32)
                    .sum::<u32>() as f32
                    / (576. * 255.),
            );
            prev = f;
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
        .run(op, LocalStage::Probe, Tool::Ffmpeg, cmd, 14400000 * 4)
        .await?;
    if out.is_empty() || out.len() % 4 != 0 {
        return Err(probe::bad(op, "incomplete audio samples"));
    }
    Ok(out)
}
