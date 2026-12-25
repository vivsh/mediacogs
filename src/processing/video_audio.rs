use super::{
    MediaInfo, RenderVideo, VideoAudio,
    audio::{gain, mix_filter},
    diagnostic::*,
    image::invalid,
    probe::AUDIO,
    render_video::OP,
    tools::{self, Runner},
    video_edits::Timeline,
};
use crate::MediaError;
use std::{fmt::Write, ops::Range, path::Path, process::Command};
const MIX_RATE: u32 = 48000;
const SOURCE_FORMAT: &str = "aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo";

/// Gain change measured from the start of a placement.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct GainRamp {
    /// Placement-relative start.
    pub start_sample: u64,
    /// Ramp length, zero for a step.
    pub duration_samples: u64,
    /// Initial gain.
    pub from_db: f32,
    /// Final gain.
    pub to_db: f32,
}
impl GainRamp {
    /// Constructs the required inputs for GainRamp.
    pub fn new(start_sample: u64, duration_samples: u64, from_db: f32, to_db: f32) -> Self {
        Self {
            start_sample,
            duration_samples,
            from_db,
            to_db,
        }
    }
}
/// One sample-aligned placement on the 48 kHz sequence clock.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct AudioPlacement<'a> {
    /// Local audio source.
    pub input: &'a Path,
    /// Source range after looping, at 48 kHz.
    pub source_samples: Range<u64>,
    /// Offset on the output clock.
    pub at_sample: u64,
    /// Decoded loop period.
    pub loop_samples: Option<u64>,
    /// Initial gain.
    pub gain_db: f32,
    /// Entry fade length.
    pub fade_in_samples: u64,
    /// Exit fade length.
    pub fade_out_samples: u64,
    /// Ordered gain automation.
    pub gain_ramps: Vec<GainRamp>,
}
impl<'a> AudioPlacement<'a> {
    /// Constructs the required inputs for AudioPlacement.
    pub fn new(input: &'a Path, source_samples: Range<u64>, at_sample: u64) -> Self {
        Self {
            input,
            source_samples,
            at_sample,
            loop_samples: None,
            gain_db: 0.0,
            fade_in_samples: 0,
            fade_out_samples: 0,
            gain_ramps: Vec::new(),
        }
    }
    /// Decoded loop period.
    pub fn with_loop_samples(mut self, value: u64) -> Self {
        self.loop_samples = Some(value);
        self
    }
    /// Initial gain.
    pub fn with_gain_db(mut self, value: f32) -> Self {
        self.gain_db = value;
        self
    }
    /// Entry fade length.
    pub fn with_fade_in_samples(mut self, value: u64) -> Self {
        self.fade_in_samples = value;
        self
    }
    /// Exit fade length.
    pub fn with_fade_out_samples(mut self, value: u64) -> Self {
        self.fade_out_samples = value;
        self
    }
    /// Ordered gain automation.
    pub fn with_gain_ramps(mut self, value: Vec<GainRamp>) -> Self {
        self.gain_ramps = value;
        self
    }
}
/// Validate the renderer’s sample arithmetic before generating filters.
fn check(p: &AudioPlacement<'_>, total: u64) -> Result<(), MediaError> {
    let len = p
        .source_samples
        .end
        .checked_sub(p.source_samples.start)
        .filter(|v| *v > 0)
        .ok_or_else(|| invalid(OP, "source range must be nonempty and ordered"))?;
    if p.at_sample.checked_add(len).is_none_or(|end| end > total)
        || p.fade_in_samples > len
        || p.fade_out_samples > len
        || !gain(p.gain_db)
        || p.loop_samples
            .is_some_and(|n| n == 0 || n > i32::MAX as u64)
    {
        return Err(invalid(
            OP,
            "invalid placement range, fade, gain or loop length",
        ));
    }
    let mut previous = 0;
    for ramp in &p.gain_ramps {
        if ramp.start_sample < previous
            || ramp.start_sample > len
            || !gain(ramp.from_db)
            || !gain(ramp.to_db)
        {
            return Err(invalid(OP, "invalid placement gain ramp"));
        }
        previous = ramp.start_sample;
    }
    Ok(())
}
/// Decode through the required source sample using the same resampler as the mix.
async fn check_source(
    r: &impl Runner,
    p: &AudioPlacement<'_>,
    input: usize,
) -> Result<(), MediaError> {
    let required = p.loop_samples.unwrap_or(p.source_samples.end);
    let mut cmd = tools::command(Tool::Ffmpeg);
    // Empty stdout is evidence of an early EOF here. Decoder errors still fail the probe.
    cmd.args(["-abort_on", "0"]);
    tools::input(&mut cmd, AUDIO, p.input, OP)?;
    cmd.args(["-map", "0:a:0", "-af"])
        .arg(format!(
            "{SOURCE_FORMAT},atrim=start_sample={}:end_sample={required}",
            required - 1
        ))
        .args([
            "-frames:a",
            "1",
            "-c:a",
            "pcm_s16le",
            "-f",
            "s16le",
            "pipe:1",
        ]);
    let sample = r
        .run(OP, LocalStage::Validation, Tool::Ffmpeg, cmd, 4)
        .await?;
    if sample.len() != 4 {
        let mut diagnostic =
            LocalMediaDiagnostic::new(LocalStage::Validation, LocalIssue::InvalidRequest);
        diagnostic.input_index = Some(input);
        return Err(diagnostic.error(OP, format!("Audio placement input {input} requires {required} decoded samples at 48 kHz but ends earlier")));
    }
    Ok(())
}

/// Round absolute positions once so fractional samples cannot accumulate across cuts.
fn samples(frame: u64, fps: u32) -> Result<u64, MediaError> {
    let n = (u128::from(frame) * u128::from(MIX_RATE) + u128::from(fps) / 2) / u128::from(fps);
    u64::try_from(n)
        .ok()
        .filter(|&n| n <= i64::MAX as u64)
        .ok_or_else(|| invalid(OP, "audio timeline exceeds sample range"))
}
fn embedded(
    graph: &mut String,
    infos: &[Option<MediaInfo>],
    timeline: &Timeline,
    fps: u32,
) -> Result<(), MediaError> {
    let mut end = 0;
    for (i, &frames) in timeline.lengths.iter().enumerate() {
        let overlap = if i == 0 { 0 } else { timeline.overlaps[i - 1] };
        let start = end - overlap;
        let first = samples(start, fps)?;
        let cross = samples(end, fps)? - first;
        end = start + frames;
        let length = samples(end, fps)? - first;
        if length == 0 || (overlap != 0 && (cross == 0 || cross > i32::MAX as u64)) {
            return Err(
                invalid(OP, "clip or transition exceeds audio filter limits")
                    .with_local_input_index(i),
            );
        }
        graph.push(';');
        if let Some(info) = infos[i].as_ref().filter(|m| m.audio().is_some()) {
            let v = info.picture().and_then(|s| s.start_us).unwrap_or(0);
            let a = info.audio().and_then(|s| s.start_us).unwrap_or(v);
            let us = i128::from(a) - i128::from(v);
            let offset = i64::try_from((us * 48 + us.signum() * 500) / 1000)
                .map_err(|_| invalid(OP, "embedded audio offset overflow"))?;
            graph.push_str(&format!("[{i}:a:0]{SOURCE_FORMAT},asetpts=PTS-STARTPTS,"));
            if offset > 0 {
                graph.push_str(&format!("adelay={offset}S:all=1,"));
            }
            if offset < 0 {
                graph.push_str(&format!(
                    "atrim=start_sample={},asetpts=PTS-STARTPTS,",
                    offset.unsigned_abs()
                ));
            }
            graph.push_str("apad,");
        } else {
            graph.push_str("anullsrc=r=48000:cl=stereo,aformat=sample_fmts=fltp,");
        }
        graph.push_str(&format!("atrim=end_sample={length},asetpts=N/SR/TB"));
        if i > 0 {
            graph.push_str(&format!("[part{i}];[join{}][part{i}]", i - 1));
            if cross == 0 {
                graph.push_str("concat=n=2:v=0:a=1");
            } else {
                graph.push_str(&format!("acrossfade=ns={cross}:c1=tri:c2=tri"));
            }
        }
        graph.push_str(&format!("[join{i}]"));
    }
    graph.push_str(&format!(";[join{}]", timeline.clip_count() - 1));
    Ok(())
}
pub(super) fn has_base(audio: VideoAudio<'_>, infos: &[Option<MediaInfo>]) -> bool {
    match audio {
        VideoAudio::Silent => false,
        VideoAudio::Replace(_) => true,
        VideoAudio::Embedded => infos.iter().flatten().any(|m| m.audio().is_some()),
    }
}
/// Align the base audio and mix independent placements against the finished picture.
pub(super) async fn append(
    r: &impl Runner,
    req: &RenderVideo<'_>,
    infos: &[Option<MediaInfo>],
    timeline: &Timeline,
    cmd: &mut Command,
    graph: &mut String,
) -> Result<(usize, bool), MediaError> {
    let base = has_base(req.audio, infos);
    if !base && req.audio_placements.is_empty() {
        return Ok((timeline.clip_count(), false));
    }
    let mut input = timeline.clip_count();
    match req.audio {
        VideoAudio::Embedded if base => embedded(graph, infos, timeline, req.fps)?,
        VideoAudio::Replace(path) => {
            tools::input(cmd, AUDIO, path, OP)
                .map_err(|e| e.with_local_input_index(req.clips.len()))?;
            // A standalone track has its own sample clock. Bound padding by
            // picture time without routing its channels through the stereo mixer.
            if req.audio_placements.is_empty() {
                let fps = u128::from(req.fps);
                let duration_us = (u128::from(timeline.frames) * 1_000_000 + fps / 2) / fps;
                if duration_us == 0 || duration_us > i64::MAX as u128 {
                    return Err(invalid(
                        OP,
                        "soundtrack duration exceeds FFmpeg time limits",
                    ));
                }
                graph.push_str(&format!(";[{input}:a:0]asetpts=PTS-STARTPTS,apad,atrim=duration={duration_us}us[soundtrack]"));
                return Ok((input + 1, true));
            }
            graph.push_str(&format!(
                ";[{input}:a:0]{SOURCE_FORMAT},asetpts=PTS-STARTPTS,apad,"
            ));
            input += 1;
        }
        _ => {}
    }
    let total = samples(timeline.frames, req.fps)?;
    if base {
        let label = if req.audio_placements.is_empty() {
            "soundtrack"
        } else {
            "baseaudio"
        };
        graph.push_str(&format!("atrim=end_sample={total}[{label}]"));
    }
    if !req.audio_placements.is_empty() {
        for (i, p) in req.audio_placements.iter().enumerate() {
            let index = input + req.clips.len() - timeline.clip_count();
            check(p, total).map_err(|e| e.with_local_input_index(index))?;
            check_source(r, p, index)
                .await
                .map_err(|e| e.with_local_input_index(index))?;
            tools::input(cmd, AUDIO, p.input, OP).map_err(|e| e.with_local_input_index(index))?;
            append_audio(graph, p, input, i)?;
            input += 1;
        }
        graph.push(';');
        if base {
            graph.push_str("[baseaudio]");
        }
        for i in 0..req.audio_placements.len() {
            graph.push_str(&format!("[m{i}]"));
        }
        graph.push_str(&mix_filter(usize::from(base) + req.audio_placements.len()));
        graph.push_str(&format!(",apad,atrim=end_sample={total}[soundtrack]"));
    }
    Ok((input, true))
}

/// Writes one sample-aligned source range with gain automation and independent entry and exit fades.
pub(super) fn append_audio(
    graph: &mut String,
    track: &AudioPlacement,
    input: usize,
    index: usize,
) -> Result<(), MediaError> {
    let bad = |_| invalid(OP, "cannot format score mix");
    let rate = MIX_RATE;
    let length = track.source_samples.end - track.source_samples.start;
    write!(graph, ";[{input}:a:0]{SOURCE_FORMAT},").map_err(bad)?;
    if let Some(length) = track.loop_samples {
        write!(graph, "aloop=loop=-1:size={length},").map_err(bad)?;
    }
    write!(
        graph,
        "atrim=start_sample={}:end_sample={},asetpts=PTS-STARTPTS,",
        track.source_samples.start, track.source_samples.end
    )
    .map_err(bad)?;
    if track.gain_ramps.is_empty() {
        write!(graph, "volume={}dB,", track.gain_db).map_err(bad)?;
    } else {
        let mut gain = track.gain_db.to_string();
        for ramp in &track.gain_ramps {
            let since = format!("(t*{rate}-{})", ramp.start_sample);
            let value = if ramp.duration_samples == 0 {
                ramp.to_db.to_string()
            } else {
                format!(
                    "({})+({})*min(1,{since}/{})",
                    ramp.from_db,
                    ramp.to_db - ramp.from_db,
                    ramp.duration_samples
                )
            };
            gain = format!("if(lt(t*{rate},{}),{gain},{value})", ramp.start_sample);
        }
        write!(
            graph,
            "asetnsamples=n={}:p=0,volume='pow(10,({gain})/20)':eval=frame,",
            rate / 1000
        )
        .map_err(bad)?;
    }
    if track.fade_in_samples != 0 {
        write!(graph, "afade=t=in:ss=0:ns={},", track.fade_in_samples).map_err(bad)?;
    }
    if track.fade_out_samples != 0 {
        write!(
            graph,
            "afade=t=out:ss={}:ns={},",
            length - track.fade_out_samples,
            track.fade_out_samples
        )
        .map_err(bad)?;
    }
    write!(graph, "adelay={}S:all=1[m{index}]", track.at_sample).map_err(bad)
}
