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
const OP: &str = "render_audio";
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
    let sample = r
        .run(op, LocalStage::Validation, Tool::Ffmpeg, cmd, 4)
        .await?;
    if sample.len() != 4 {
        let mut diagnostic =
            LocalMediaDiagnostic::new(LocalStage::Validation, LocalIssue::InvalidRequest);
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
        .run(op, LocalStage::Validation, Tool::Ffmpeg, cmd, 16384)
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
) -> Result<(), MediaError> {
    let rate = 48000;
    let bad = |_| invalid(OP, "cannot format gain automation");
    if track.ramps.is_empty() {
        write!(graph, "volume={}dB,", track.gain_db).map_err(bad)?;
    } else {
        let mut gain = track.gain_db.to_string();
        for ramp in &track.ramps {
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
    if entry != 0 {
        write!(graph, "afade=t=in:ss=0:ns={},", entry).map_err(bad)?;
    }
    if exit != 0 {
        write!(graph, "afade=t=out:ss={}:ns={},", length - exit, exit).map_err(bad)?;
    }
    Ok(())
}

impl private::Sealed for RenderAudio<'_> {}
impl LocalRequest for RenderAudio<'_> {
    type Output = ();
}
impl ExecuteLocal<RenderAudio<'_>> for MediaProcessor {
    async fn execute(&self, req: RenderAudio<'_>) -> Result<(), MediaError> {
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
                    if !matches!(
                        b,
                        32 | 40 | 48 | 56 | 64 | 80 | 96 | 112 | 128 | 160 | 192 | 224 | 256 | 320
                    ) {
                        return Err(invalid(OP, "unsupported MP3 bitrate"));
                    }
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
        m.clips
            .iter()
            .chain(m.placements.iter().map(|(_, c)| c))
            .flat_map(|c| &c.effects)
            .chain(&m.effects)
            .filter(|e| matches!(e, AudioEffect::Normalize { .. }))
            .count()
    });
    let records = r
        .run(op, LocalStage::Render, Tool::Ffmpeg, cmd, expected * 256)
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
fn filters(
    fx: &[AudioEffect<'_>],
    length: Option<u64>,
    op: &'static str,
    graph: &mut String,
    cmd: &mut Command,
    input: &mut usize,
) -> Result<Option<u64>, MediaError> {
    let mut len = length;
    if fx.len() > 32 {
        return Err(invalid(op, "at most 32 audio effects per chain"));
    }
    for &effect in fx {
        use AudioEffect::*;
        let hz_ok = |x| (1..24000).contains(&x);
        let filter = match effect {
            HighPass { hz } if hz_ok(hz) => format!("highpass=f={hz}"),
            LowPass { hz } if hz_ok(hz) => format!("lowpass=f={hz}"),
            Equalizer { hz, q, gain_db }
                if hz_ok(hz) && (0.01..=100.).contains(&q) && gain(gain_db) =>
            {
                format!("equalizer=f={hz}:t=q:w={q}:g={gain_db}")
            }
            Compressor {
                threshold_db,
                ratio,
                attack,
                release,
            } if (-60.0..=0.).contains(&threshold_db)
                && (1.0..=20.).contains(&ratio)
                && (0.01..=2000.).contains(&(attack.as_secs_f64() * 1000.))
                && (0.01..=9000.).contains(&(release.as_secs_f64() * 1000.)) =>
            {
                format!(
                    "acompressor=threshold={}:ratio={ratio}:attack={}:release={}",
                    10f64.powf(threshold_db as f64 / 20.),
                    attack.as_secs_f64() * 1000.,
                    release.as_secs_f64() * 1000.
                )
            }
            Limiter { peak_db } if (-24.0..=0.).contains(&peak_db) => format!(
                "alimiter=limit={}:level=0:latency=1",
                10f64.powf(peak_db as f64 / 20.)
            ),
            Normalize { lufs, true_peak_db }
                if (-70.0..=-5.).contains(&lufs) && (-9.0..=0.).contains(&true_peak_db) =>
            {
                // The side branch stops after the first integrated measurement above the EBU gate.
                format!(
                    "asplit=2[measure][signal];[measure]ebur128=metadata=1,ametadata=mode=select:key=lavfi.r128.I:value=-70:function=expr:expr='gt(VALUE1,VALUE2)',atrim=end_sample=1,ametadata=print:key=lavfi.r128.I:file=-,anullsink;[signal]loudnorm=I={lufs}:TP={true_peak_db},{SOURCE_FORMAT}"
                )
            }
            Tempo { factor } if (0.5..=2.).contains(&factor) => {
                let n = len.ok_or_else(|| invalid(op, "tempo is a clip-only effect"))?;
                let target = (n as f64 / factor).round() as u64;
                if target == 0 || target > i64::MAX as u64 {
                    return Err(invalid(op, "tempo duration outside supported range"));
                }
                len = Some(target);
                format!("atempo={factor},apad=whole_len={target},atrim=end_sample={target}")
            }
            Pitch { semitones } if (-12.0..=12.).contains(&semitones) => {
                let rate = (48000. * 2f64.powf(semitones / 12.)).round();
                format!("asetrate={rate},aresample=48000,atempo={}", 48000. / rate)
            }
            Echo { delay, decay }
                if (1..=90000).contains(&delay.as_millis()) && (0.0..=1.).contains(&decay) =>
            {
                format!("aecho=1:1:{}:{decay}", delay.as_secs_f64() * 1000.)
            }
            Reverb { impulse, wet } if (0.0..=1.).contains(&wet) => {
                let i = *input;
                tools::input(cmd, AUDIO, impulse, op)?;
                *input += 1;
                graph.push_str(&format!(",asplit=2[dry{i}][wet{i}];[{i}:a:0]{SOURCE_FORMAT}[ir{i}];[wet{i}][ir{i}]afir=maxir=10:dry=1:wet=1[conv{i}];[dry{i}][conv{i}]amix=inputs=2:weights='{} {wet}':normalize=0:duration=first",1.-wet));
                continue;
            }
            _ => return Err(invalid(op, "invalid audio effect controls")),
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

async fn selection(
    r: &impl Runner,
    clip: &AudioClip<'_>,
    index: usize,
    op: &'static str,
    need_len: bool,
    graph: &mut String,
) -> Result<Option<u64>, MediaError> {
    let trim = clip
        .trim
        .clone()
        .map(|range| Ok::<_, MediaError>(range.start.resolve(op)?..range.end.resolve(op)?))
        .transpose()?;
    if trim.as_ref().is_some_and(|s| s.is_empty()) {
        return Err(invalid(op, "empty or reversed source selection"));
    }
    let cap = clip.max_duration.map(|t| positive(t, op)).transpose()?;
    let mut len = trim.as_ref().map(|v| v.end - v.start);
    let bounded = |n| {
        if n > 48000 * 120 {
            Err(invalid(op, "loop period exceeds 120 seconds"))
        } else {
            Ok(n)
        }
    };
    if let Some(AudioLoop::First(p)) = clip.repeat {
        let size = bounded(positive(p, op)?)?;
        if trim.is_none() {
            return Err(invalid(op, "a loop period requires a finite trim range"));
        }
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
        let mut size = bounded(len.ok_or_else(|| invalid(op, "missing loop extent"))?)?;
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
        if ramp.start_sample < previous
            || ramp.start_sample > length
            || !gain(ramp.from_db)
            || !gain(ramp.to_db)
        {
            return Err(invalid(op, "invalid gain automation"));
        }
        previous = ramp.start_sample;
    }
    Ok((entry, exit))
}
fn joins(mix: &AudioMix<'_>, op: &'static str) -> Result<Vec<(u64, FadeCurve)>, MediaError> {
    let mut joins = vec![(0, FadeCurve::Linear); mix.clips.len() + 1];
    for &(i, AudioTransition::Crossfade { duration, curve }) in &mix.transitions {
        if i >= mix.clips.len().saturating_sub(1) || joins[i + 1].0 != 0 {
            return Err(invalid(
                op,
                "duplicate or unavailable audio transition boundary",
            ));
        }
        let n = positive(duration, op)?;
        if n > i32::MAX as u64 {
            return Err(invalid(op, "crossfade exceeds sample limit"));
        }
        joins[i + 1] = (n, curve)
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
    let seq = mix.clips.len();
    let count = seq + mix.placements.len();
    if !(1..=256).contains(&count) {
        return Err(invalid(op, "audio mix requires 1 to 256 sources"));
    }
    let boundaries = joins(mix, op)?;
    let mut input = first;
    let mut elapsed = 0u64;
    let mut duration = 0u64;
    let mut labels = String::new();
    let sources = mix
        .clips
        .iter()
        .map(|c| (AudioTime::Samples(0), c))
        .chain(mix.placements.iter().map(|(t, c)| (*t, c)));
    for (i, (at, clip)) in sources.enumerate() {
        let index = first + omitted + i;
        let indexed = |e: MediaError| e.with_local_input_index(index);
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
            movie.is_some() || !mix.transitions.is_empty() || !mix.effects.is_empty(),
            graph,
        )
        .await
        .map_err(indexed)?;
        let len = filters(&clip.effects, len, op, graph, cmd, &mut input)
            .map_err(indexed)?
            .unwrap_or(0);
        let (entry, exit) = validate_automation(clip, len, op).map_err(indexed)?;
        graph.push(',');
        envelope(graph, clip, len, entry, exit)?;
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
        if mix
            .effects
            .iter()
            .any(|fx| matches!(fx, AudioEffect::Tempo { .. }))
        {
            return Err(invalid(op, "tempo requires a clip"));
        }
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
