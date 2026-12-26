use super::{
    audio::gain,
    client::private,
    image::invalid,
    probe::AUDIO,
    tools::{self, Runner},
    *,
};
use crate::MediaError;
use std::{fmt::Write, path::Path, process::Command};
const OP: &str = RenderAudio::OPERATION;
pub(super) const SOURCE_FORMAT: &str =
    "aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo";
/// Decode through the required source sample using the same resampler as the mix.
async fn check_source(
    r: &impl Runner,
    path: &Path,
    required: u64,
    op: &'static str,
    input: usize,
) -> Result<(), MediaError> {
    let mut cmd = tools::command(Tool::Ffmpeg);
    // Empty stdout is evidence of an early EOF here. Decoder errors still fail the probe.
    cmd.args(["-abort_on", "0"]);
    tools::input(&mut cmd, AUDIO, path, op)?;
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
    let sample = r.run(op, Stage::Validation, Tool::Ffmpeg, cmd, 4).await?;
    if sample.len() != 4 {
        let mut diagnostic = Diagnostic::new(Stage::Validation, Issue::InvalidRequest);
        diagnostic.input_index = Some(input);
        return Err(diagnostic.error(op, format!("Audio placement input {input} requires {required} decoded samples at 48 kHz but ends earlier")));
    }
    Ok(())
}

/// Measure only the usable prefix. PCM ends on a sample boundary, so the
/// final microsecond clock uniquely identifies the sample count at 48 kHz.
async fn prefix_samples(
    r: &impl Runner,
    path: &Path,
    cap: u64,
    op: &'static str,
) -> Result<u64, MediaError> {
    let mut cmd = tools::command(Tool::Ffmpeg);
    cmd.args(["-nostats", "-stats_period", "3600", "-progress", "pipe:1"]);
    tools::input(&mut cmd, AUDIO, path, op)?;
    cmd.args(["-map", "0:a:0", "-af"])
        .arg(format!(
            "{SOURCE_FORMAT},atrim=end_sample={cap},asetpts=N/SR/TB"
        ))
        .args(["-c:a", "pcm_s16le", "-f", "null", "-"]);
    let data = r
        .run(op, Stage::Validation, Tool::Ffmpeg, cmd, 16384)
        .await?;
    let us = tools::progress_value(&data, op, "out_time_us=")?;
    let n = AudioTime::Duration(std::time::Duration::from_micros(us)).resolve(op)?;
    if n == 0 || n > cap {
        return Err(probe::bad(op, "invalid capped audio duration"));
    }
    Ok(n)
}

fn envelope(
    graph: &mut String,
    track: &AudioClip<'_>,
    length: u64,
    entry: u64,
    exit: u64,
    op: &'static str,
) -> Result<(), MediaError> {
    let rate = 48000;
    let bad = |_| invalid(OP, "cannot format gain automation");
    if track.ramps.is_empty() {
        write!(graph, "volume={}dB,", track.gain_db).map_err(bad)?;
    } else {
        let mut curve = track.gain_db.to_string();
        for ramp in &track.ramps {
            let start_sample = ramp.start.resolve(op)?;
            let duration_samples = ramp.duration.resolve(op)?;
            let since = format!("(t*{rate}-{})", start_sample);
            let value = if duration_samples == 0 {
                ramp.to_db.to_string()
            } else {
                format!(
                    "({})+({})*min(1,{since}/{})",
                    ramp.from_db,
                    ramp.to_db - ramp.from_db,
                    duration_samples
                )
            };
            curve = format!("if(lt(t*{rate},{}),{curve},{value})", start_sample);
        }
        write!(
            graph,
            "asetnsamples=n={}:p=0,volume='pow(10,({curve})/20)':eval=frame,",
            rate / 1000
        )
        .map_err(bad)?;
    }
    if entry != 0 {
        write!(graph, "afade=t=in:ss=0:ns={},", entry).map_err(bad)?;
    }
    if exit != 0 {
        write!(graph, "afade=t=out:ss={}:ns={},", length - exit, exit).map_err(bad)?;
    }
    Ok(())
}

impl private::Sealed for RenderAudio<'_> {}
impl Request for RenderAudio<'_> {
    type Output = ();
    const OPERATION: &'static str = "render_audio";
}
impl Execute<RenderAudio<'_>> for MediaProcessor {
    async fn execute(&self, req: RenderAudio<'_>) -> Result<(), MediaError> {
        if let AudioEncoding::Mp3 { bitrate_kbps: b } = req.encoding
            && !matches!(
                b,
                32 | 40 | 48 | 56 | 64 | 80 | 96 | 112 | 128 | 160 | 192 | 224 | 256 | 320
            )
        {
            return Err(invalid(OP, "unsupported MP3 bitrate").before_publication());
        }
        validate_mix(req.mix, OP).map_err(MediaError::before_publication)?;
        tools::render(OP, req.output, async |path| {
            let mut cmd = tools::command(Tool::Ffmpeg);
            let mut graph = String::new();
            append(self, OP, req.mix, (&mut cmd, &mut graph), 0, 0, None).await?;
            cmd.args(["-filter_complex", &graph, "-map", "[soundtrack]"]);
            let profile = match req.encoding {
                AudioEncoding::WavPcm24 => {
                    cmd.args(["-c:a", "pcm_s24le", "-f", "wav"]);
                    MediaProfile::WavPcm24Stereo48Khz
                }
                AudioEncoding::Mp3 { bitrate_kbps: b } => {
                    tools::check_list(self, OP, Tool::Ffmpeg, "-encoders", &["libmp3lame"]).await?;
                    cmd.args(["-c:a", "libmp3lame", "-b:a", &format!("{b}k"), "-f", "mp3"]);
                    MediaProfile::Audio
                }
            };
            cmd.arg(path);
            encode(self, OP, cmd, Some(req.mix)).await?;
            probe::verify(self, OP, path, profile).await
        })
        .await
    }
}

/// One small stdout record per normalization proves the signal passed the
/// integrated loudness gate. Check before publishing, even with an audible base.
pub(super) async fn encode(
    r: &impl Runner,
    op: &'static str,
    cmd: Command,
    mix: Option<&AudioMix<'_>>,
) -> Result<(), MediaError> {
    let expected = mix.map_or(0, |m| {
        m.sequence
            .iter()
            .map(|(_, clip)| clip)
            .chain(m.placements.iter().map(|(_, c)| c))
            .flat_map(|c| &c.effects)
            .chain(&m.effects)
            .filter(|e| matches!(e, AudioEffect::Normalize { .. }))
            .count()
    });
    let records = r
        .run(op, Stage::Render, Tool::Ffmpeg, cmd, expected * 256)
        .await?;
    if records
        .split(|b| *b == b'\n')
        .filter(|line| line.starts_with(b"lavfi.r128.I="))
        .count()
        != expected
    {
        return Err(invalid(
            op,
            "cannot normalize an input with no measurable integrated loudness (silence or too short)",
        ));
    }
    Ok(())
}

fn positive(t: AudioTime, op: &'static str) -> Result<u64, MediaError> {
    let n = t.resolve(op)?;
    if n == 0 {
        return Err(invalid(op, "expected a positive sample duration"));
    }
    Ok(n)
}
fn validate_effects(
    fx: &[AudioEffect<'_>],
    clip: bool,
    op: &'static str,
) -> Result<(), MediaError> {
    if fx.len() > 32 {
        return Err(invalid(op, "at most 32 audio effects per chain"));
    }
    for (index, &effect) in fx.iter().enumerate() {
        use AudioEffect::*;
        let hz_ok = |hz| (1..24000).contains(&hz);
        let valid = match effect {
            HighPass { hz } | LowPass { hz } => hz_ok(hz),
            Equalizer { hz, q, gain_db } => {
                hz_ok(hz) && (0.01..=100.).contains(&q) && gain(gain_db)
            }
            Compressor {
                threshold_db,
                ratio,
                attack,
                release,
            } => {
                (-60.0..=0.).contains(&threshold_db)
                    && (1.0..=20.).contains(&ratio)
                    && (0.01..=2000.).contains(&(attack.as_secs_f64() * 1000.))
                    && (0.01..=9000.).contains(&(release.as_secs_f64() * 1000.))
            }
            Limiter { peak_db } => (-24.0..=0.).contains(&peak_db),
            Normalize { lufs, true_peak_db } => {
                (-70.0..=-5.).contains(&lufs) && (-9.0..=0.).contains(&true_peak_db)
            }
            Tempo { factor } => clip && (0.5..=2.).contains(&factor),
            Pitch { semitones } => (-12.0..=12.).contains(&semitones),
            Echo { delay, decay } => {
                (1..=90000).contains(&delay.as_millis()) && (0.0..=1.).contains(&decay)
            }
            Reverb { wet, .. } => (0.0..=1.).contains(&wet),
        };
        if !valid {
            return Err(invalid(op, "invalid audio effect controls")
                .at_input(crate::error::InputLocation::Effect(index)));
        }
    }
    Ok(())
}
fn filters(
    fx: &[AudioEffect<'_>],
    length: Option<u64>,
    op: &'static str,
    graph: &mut String,
    cmd: &mut Command,
    input: &mut usize,
) -> Result<Option<u64>, MediaError> {
    let mut len = length;
    for &effect in fx {
        use AudioEffect::*;
        let filter = match effect {
            HighPass { hz } => format!("highpass=f={hz}"),
            LowPass { hz } => format!("lowpass=f={hz}"),
            Equalizer { hz, q, gain_db } => {
                format!("equalizer=f={hz}:t=q:w={q}:g={gain_db}")
            }
            Compressor {
                threshold_db,
                ratio,
                attack,
                release,
            } => {
                format!(
                    "acompressor=threshold={}:ratio={ratio}:attack={}:release={}",
                    10f64.powf(threshold_db as f64 / 20.),
                    attack.as_secs_f64() * 1000.,
                    release.as_secs_f64() * 1000.
                )
            }
            Limiter { peak_db } => format!(
                "alimiter=limit={}:level=0:latency=1",
                10f64.powf(peak_db as f64 / 20.)
            ),
            Normalize { lufs, true_peak_db } => {
                // The side branch stops after the first integrated measurement above the EBU gate.
                format!(
                    "asplit=2[measure][signal];[measure]ebur128=metadata=1,ametadata=mode=select:key=lavfi.r128.I:value=-70:function=expr:expr='gt(VALUE1,VALUE2)',atrim=end_sample=1,ametadata=print:key=lavfi.r128.I:file=-,anullsink;[signal]loudnorm=I={lufs}:TP={true_peak_db},{SOURCE_FORMAT}"
                )
            }
            Tempo { factor } => {
                let n = len.ok_or_else(|| invalid(op, "tempo is a clip-only effect"))?;
                let target = (n as f64 / factor).round() as u64;
                if target == 0 || target > i64::MAX as u64 {
                    return Err(invalid(op, "tempo duration outside supported range"));
                }
                len = Some(target);
                format!("atempo={factor},apad=whole_len={target},atrim=end_sample={target}")
            }
            Pitch { semitones } => {
                let rate = (48000. * 2f64.powf(semitones / 12.)).round();
                format!("asetrate={rate},aresample=48000,atempo={}", 48000. / rate)
            }
            Echo { delay, decay } => {
                format!("aecho=1:1:{}:{decay}", delay.as_secs_f64() * 1000.)
            }
            Reverb { impulse, wet } => {
                let i = *input;
                tools::input(cmd, AUDIO, impulse, op)?;
                *input += 1;
                graph.push_str(&format!(",asplit=2[dry{i}][wet{i}];[{i}:a:0]{SOURCE_FORMAT}[ir{i}];[wet{i}][ir{i}]afir=maxir=10:dry=1:wet=1[conv{i}];[dry{i}][conv{i}]amix=inputs=2:weights='{} {wet}':normalize=0:duration=first",1.-wet));
                continue;
            }
        };
        graph.push(',');
        graph.push_str(&filter);
    }
    if !fx.is_empty() {
        graph.push_str(&format!(",{SOURCE_FORMAT}"));
        if let Some(n) = len {
            graph.push_str(&format!(
                ",apad=whole_len={n},atrim=end_sample={n},asetpts=N/SR/TB"
            ))
        }
    }
    Ok(len)
}

fn bounded_loop(samples: u64, op: &'static str) -> Result<u64, MediaError> {
    if samples > 48000 * 120 {
        return Err(invalid(op, "loop period exceeds 120 seconds"));
    }
    Ok(samples)
}

fn selection_options(
    clip: &AudioClip<'_>,
    op: &'static str,
) -> Result<(Option<std::ops::Range<u64>>, Option<u64>), MediaError> {
    let trim = clip
        .trim
        .clone()
        .map(|range| Ok::<_, MediaError>(range.start.resolve(op)?..range.end.resolve(op)?))
        .transpose()?;
    if trim.as_ref().is_some_and(|s| s.is_empty()) {
        return Err(invalid(op, "empty or reversed source selection"));
    }
    let cap = clip.limit.map(|t| positive(t, op)).transpose()?;
    Ok((trim, cap))
}

async fn selection(
    r: &impl Runner,
    clip: &AudioClip<'_>,
    index: usize,
    op: &'static str,
    need_len: bool,
    graph: &mut String,
) -> Result<Option<u64>, MediaError> {
    let (trim, cap) = selection_options(clip, op)?;
    let mut len = trim.as_ref().map(|v| v.end - v.start);
    if let Some(AudioLoop::First(p)) = clip.repeat {
        let size = bounded_loop(positive(p, op)?, op)?;
        check_source(r, clip.input, size, op, index).await?;
        graph.push_str(&format!(",aloop=loop=-1:size={size}"));
    } else if let Some(s) = &trim {
        check_source(r, clip.input, s.end, op, index).await?;
    } else if need_len
        || clip.repeat.is_some()
        || !clip.effects.is_empty()
        || !clip.ramps.is_empty()
        || clip.fade_out.resolve(op)? != 0
        || clip.fade_in.resolve(op)? != 0
    {
        len = Some(match (cap, clip.repeat) {
            (Some(cap), None) => prefix_samples(r, clip.input, cap, op).await?,
            _ => probe::samples(r, CountAudioSamples::new(clip.input, 48000)).await?,
        });
    }
    if let Some(s) = trim {
        graph.push_str(&format!(
            ",atrim=start_sample={}:end_sample={}",
            s.start, s.end
        ))
    }
    if let Some(repeat @ (AudioLoop::Selected(_) | AudioLoop::Seamless { .. })) = clip.repeat {
        let mut size = bounded_loop(len.ok_or_else(|| invalid(op, "missing loop extent"))?, op)?;
        let duration = match repeat {
            AudioLoop::Selected(t) => t,
            AudioLoop::Seamless { duration, overlap } => {
                let overlap = positive(overlap, op)?;
                if overlap > size / 2 {
                    return Err(invalid(op, "audio loop overlap exceeds half the selection"));
                }
                size -= overlap;
                graph.push_str(&format!(",asetpts=N/SR/TB,asplit=2[h{index}][t{index}];[h{index}]atrim=start_sample={overlap},asetpts=N/SR/TB[body{index}];[t{index}]atrim=end_sample={overlap}[end{index}];[body{index}][end{index}]acrossfade=ns={overlap}"));
                duration
            }
            _ => return Err(invalid(op, "invalid loop selection")),
        };
        let total = positive(duration, op)?;
        graph.push_str(&format!(
            ",aloop=loop=-1:size={size},atrim=end_sample={total}"
        ));
        len = Some(total);
    }
    if let Some(cap) = cap {
        len = len.map(|v| v.min(cap));
        graph.push_str(&format!(",atrim=end_sample={cap}"))
    }
    graph.push_str(",asetpts=PTS-STARTPTS");
    Ok(len)
}

fn validate_automation(
    c: &AudioClip<'_>,
    length: u64,
    op: &'static str,
) -> Result<(u64, u64), MediaError> {
    let entry = c.fade_in.resolve(op)?;
    let exit = c.fade_out.resolve(op)?;
    if entry > length || exit > length || !gain(c.gain_db) || c.ramps.len() > 128 {
        return Err(invalid(
            op,
            "fade, gain or ramp count outside supported limits",
        ));
    }
    let mut previous = 0;
    for ramp in &c.ramps {
        let start = ramp.start.resolve(op)?;
        ramp.duration.resolve(op)?;
        if start < previous || start > length || !gain(ramp.from_db) || !gain(ramp.to_db) {
            return Err(invalid(op, "invalid gain automation"));
        }
        previous = start;
    }
    Ok((entry, exit))
}
fn joins(mix: &AudioMix<'_>, op: &'static str) -> Result<Vec<(u64, FadeCurve)>, MediaError> {
    if !(1..=256).contains(&(mix.sequence.len() + mix.placements.len())) {
        return Err(invalid(op, "audio mix requires 1 to 256 sources"));
    }
    let mut joins = vec![(0, FadeCurve::Linear); mix.sequence.len() + 1];
    for (i, (transition, _)) in mix.sequence.iter().enumerate() {
        let Some(AudioTransition::Crossfade { duration, curve }) = *transition else {
            continue;
        };
        if i == 0 {
            return Err(invalid(op, "audio crossfade requires a preceding clip")
                .at_input(crate::error::InputLocation::AudioClip(i)));
        }
        let locate = |e: MediaError| e.at_input(crate::error::InputLocation::AudioClip(i));
        let n = positive(duration, op).map_err(locate)?;
        if n > i32::MAX as u64 {
            return Err(locate(invalid(op, "crossfade exceeds sample limit")));
        }
        joins[i] = (n, curve);
    }
    Ok(joins)
}
fn join(
    graph: &mut String,
    labels: &mut String,
    i: usize,
    seq: usize,
    overlap: u64,
    curve: FadeCurve,
) {
    if i > 0 {
        let prev = if i == 1 {
            "m0".into()
        } else {
            format!("seq{}", i - 1)
        };
        let join = if overlap == 0 {
            "concat=n=2:v=0:a=1".into()
        } else {
            let c = match curve {
                FadeCurve::Linear => "tri",
                FadeCurve::EqualPower => "qsin",
            };
            format!("acrossfade=ns={overlap}:c1={c}:c2={c}")
        };
        graph.push_str(&format!(";[{prev}][m{i}]{join}[seq{i}]"))
    }
    if i + 1 == seq {
        if i == 0 {
            labels.push_str("[m0]")
        } else {
            labels.push_str(&format!("[seq{i}]"))
        }
    }
}
/// Emit a stereo mix directly into either render graph. Return the next free tool input.
/// Verify requested controls without opening a source, even for a silent delivery.
pub(super) fn validate_mix(mix: &AudioMix<'_>, op: &'static str) -> Result<(), MediaError> {
    joins(mix, op)?;
    for (index, (_, clip)) in mix.sequence.iter().enumerate() {
        validate_clip(clip, op)
            .map_err(|e| e.at_input(crate::error::InputLocation::AudioClip(index)))?;
    }
    for (index, (start, clip)) in mix.placements.iter().enumerate() {
        let location = crate::error::InputLocation::Placement(index);
        start.resolve(op).map_err(|e| e.at_input(location))?;
        validate_clip(clip, op).map_err(|e| e.at_input(location))?;
    }
    validate_effects(&mix.effects, false, op)
}

fn validate_clip(clip: &AudioClip<'_>, op: &'static str) -> Result<(), MediaError> {
    let (trim, _) = selection_options(clip, op)?;
    match clip.repeat {
        Some(AudioLoop::First(period)) => {
            bounded_loop(positive(period, op)?, op)?;
            if trim.is_none() {
                return Err(invalid(op, "a loop period requires a finite trim range"));
            }
        }
        Some(AudioLoop::Selected(duration)) => {
            positive(duration, op)?;
        }
        Some(AudioLoop::Seamless { duration, overlap }) => {
            positive(duration, op)?;
            positive(overlap, op)?;
        }
        None => {}
    }
    validate_automation(clip, u64::MAX, op)?;
    validate_effects(&clip.effects, true, op)
}

pub(super) async fn append(
    r: &impl Runner,
    op: &'static str,
    mix: &AudioMix<'_>,
    nodes: (&mut Command, &mut String),
    first: usize,
    omitted: usize,
    movie: Option<(u64, bool)>,
) -> Result<usize, MediaError> {
    let (cmd, graph) = nodes;
    let seq = mix.sequence.len();
    let boundaries = joins(mix, op)?;
    let has_transitions = boundaries.iter().any(|&(n, _)| n != 0);
    let mut input = first;
    let mut elapsed = 0u64;
    let mut duration = 0u64;
    let mut labels = String::new();
    let sources = mix
        .sequence
        .iter()
        .map(|(_, clip)| (AudioTime::Samples(0), clip))
        .chain(mix.placements.iter().map(|(t, c)| (*t, c)));
    for (i, (at, clip)) in sources.enumerate() {
        let index = first + omitted + i;
        let location = if i < seq {
            crate::error::InputLocation::AudioClip(i)
        } else {
            crate::error::InputLocation::Placement(i - seq)
        };
        let indexed = |e: MediaError| e.with_local_input_index(index).at_input(location);
        let start = at.resolve(op).map_err(indexed)?;
        tools::input(cmd, AUDIO, clip.input, op).map_err(indexed)?;
        if !graph.is_empty() {
            graph.push(';')
        }
        graph.push_str(&format!("[{input}:a:0]{SOURCE_FORMAT}"));
        input += 1;
        let len = selection(
            r,
            clip,
            index,
            op,
            movie.is_some() || has_transitions || !mix.effects.is_empty(),
            graph,
        )
        .await
        .map_err(indexed)?;
        let len = filters(&clip.effects, len, op, graph, cmd, &mut input)
            .map_err(indexed)?
            .unwrap_or(0);
        let (entry, exit) = validate_automation(clip, len, op).map_err(indexed)?;
        graph.push(',');
        envelope(graph, clip, len, entry, exit, op).map_err(indexed)?;
        graph.push_str(&format!("adelay={start}S:all=1[m{i}]"));
        let end = if i < seq {
            let (overlap, curve) = boundaries[i];
            if len < overlap + boundaries[i + 1].0 {
                return Err(indexed(invalid(
                    op,
                    "audio crossfades exceed clip duration",
                )));
            }
            join(graph, &mut labels, i, seq, overlap, curve);
            elapsed = elapsed
                .checked_add(len - overlap)
                .ok_or_else(|| invalid(op, "audio duration overflow"))?;
            elapsed
        } else {
            labels.push_str(&format!("[m{i}]"));
            start
                .checked_add(len)
                .ok_or_else(|| invalid(op, "audio position overflow"))?
        };
        if end > i64::MAX as u64 || movie.is_some_and(|(n, _)| end > n) {
            return Err(indexed(invalid(op, "audio exceeds output clock")));
        }
        duration = duration.max(end);
    }
    let base = movie.is_some_and(|(_, base)| base);
    let mut tracks = usize::from(seq > 0) + mix.placements.len();
    graph.push(';');
    if !mix.effects.is_empty() {
        graph.push_str(&format!(
            "{labels}amix=inputs={tracks}:duration=longest:normalize=0"
        ));
        filters(&mix.effects, Some(duration), op, graph, cmd, &mut input)?;
        graph.push_str("[bus];");
        labels = "[bus]".into();
        tracks = 1;
    }
    if base {
        graph.push_str("[baseaudio]");
        tracks += 1
    }
    graph.push_str(&labels);
    graph.push_str(&audio::mix_filter(tracks));
    if let Some((n, _)) = movie {
        graph.push_str(&format!(",apad,atrim=end_sample={n}"))
    }
    graph.push_str("[soundtrack]");
    if graph.len() > 120000 {
        return Err(invalid(op, "audio filter graph exceeds command budget"));
    }
    Ok(input)
}

#[cfg(test)]
#[path = "tests/render_audio.rs"]
mod tests;
