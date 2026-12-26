use super::{
    Execute, MediaProcessor, Request,
    client::private,
    diagnostic::*,
    image::invalid,
    probe::AUDIO,
    tools::{self, Runner},
};
use crate::MediaError;
use std::ops::Range;
use std::{path::Path, time::Duration};
/// Playback measurement with ordinary negative outcomes distinct from decoder failures.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AudibleSpan {
    /// Sustained audible extent, including pauses in between.
    Found(Range<Duration>),
    /// Recording contains no sustained audible windows.
    NoSustainedAudio,
    /// Recording exceeds the request limit.
    BeyondLimit,
}
/// Finds sustained audible windows without trimming internal pauses.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct DetectAudibleSpan<'a> {
    /// Local input file.
    pub(super) input: &'a Path,
    /// Maximum accepted recording duration.
    pub(super) max_duration: Duration,
}
impl<'a> DetectAudibleSpan<'a> {
    /// Returns the requested input.
    pub fn input(&self) -> &'a Path {
        self.input
    }
    /// Returns the requested max duration.
    pub fn max_duration(&self) -> Duration {
        self.max_duration
    }

    /// Constructs the required inputs for DetectAudibleSpan.
    pub fn new(input: &'a Path, max_duration: Duration) -> Self {
        Self {
            input,
            max_duration,
        }
    }
}
impl private::Sealed for DetectAudibleSpan<'_> {}
impl Request for DetectAudibleSpan<'_> {
    type Output = AudibleSpan;
    const OPERATION: &'static str = "detect_audible_span";
}
impl Execute<DetectAudibleSpan<'_>> for MediaProcessor {
    async fn execute(&self, req: DetectAudibleSpan<'_>) -> Result<AudibleSpan, MediaError> {
        audible(self, req).await
    }
}

pub(super) fn mix_filter(count: usize) -> String {
    format!("amix=inputs={count}:duration=longest:normalize=0,alimiter=level=0:latency=1")
}
pub(super) fn gain(value: f32) -> bool {
    (-96.0..=24.0).contains(&value)
}
/// Decode enough samples to distinguish an overlong audition from an ordinary silent recording.
async fn audible(r: &impl Runner, req: DetectAudibleSpan<'_>) -> Result<AudibleSpan, MediaError> {
    const OP: &str = DetectAudibleSpan::OPERATION;
    let max_samples = req.max_duration.as_nanos() * 8000 / 1_000_000_000;
    if !(1..i64::MAX as u128).contains(&max_samples) {
        return Err(invalid(
            OP,
            "analysis duration is outside the representable 8 kHz sample range",
        ));
    }
    let max_samples = max_samples as u64;
    tools::staged(
        OP,
        None,
        Stage::Probe,
        "Measurement completed",
        async |dir| {
            let pcm = dir.join("audition.pcm");
            let mut cmd = tools::command(Tool::Ffmpeg);
            tools::input(&mut cmd, AUDIO, req.input, OP)?;
            cmd.args(["-map", "0:a:0", "-ac", "1", "-ar", "8000", "-af"])
                .arg(format!(
                    "aresample=8000,atrim=end_sample={}",
                    max_samples + 1
                ))
                .args(["-f", "s16le"])
                .arg(&pcm);
            r.run(OP, Stage::Probe, Tool::Ffmpeg, cmd, 0).await?;
            let bytes = tokio::fs::metadata(&pcm)
                .await
                .map_err(|e| io_error(OP, Stage::Probe, e))?
                .len();
            if bytes > max_samples * 2 {
                return Ok(AudibleSpan::BeyondLimit);
            }
            if bytes == 0 || bytes % 2 != 0 {
                return Err(Diagnostic::new(Stage::Probe, Issue::InvalidMedia)
                    .error(OP, "decoder returned incomplete PCM samples"));
            }
            let windows = bytes / 320;
            let mut peak = 0;
            scan_windows(&pcm, windows, |_, power| peak = peak.max(power)).await?;
            let threshold = (peak / 256).max(10000);
            let (mut previous, mut first, mut end) = (false, None, 0);
            scan_windows(&pcm, windows, |i, power| {
                let active = power >= threshold;
                if active && previous {
                    first.get_or_insert(i - 1);
                    end = i + 1;
                }
                previous = active;
            })
            .await?;
            Ok(match first {
                Some(start) => AudibleSpan::Found(
                    Duration::from_millis(start * 20)..Duration::from_millis(end * 20),
                ),
                None => AudibleSpan::NoSustainedAudio,
            })
        },
    )
    .await
}

/// Visit complete 20 ms windows using bounded memory, preserving the on-disk recording for a second pass.
async fn scan_windows(
    path: &Path,
    count: u64,
    mut visit: impl FnMut(u64, i64) + Send,
) -> Result<(), MediaError> {
    use tokio::io::AsyncReadExt;
    let io = |e| io_error(DetectAudibleSpan::OPERATION, Stage::Probe, e);
    let mut reader = tokio::io::BufReader::new(tokio::fs::File::open(path).await.map_err(io)?);
    let mut window = [0u8; 320];
    for index in 0..count {
        reader.read_exact(&mut window).await.map_err(io)?;
        let energy = window
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| i64::from(i16::from_le_bytes(*p)).pow(2))
            .sum::<i64>()
            / 160;
        visit(index, energy);
    }
    Ok(())
}
