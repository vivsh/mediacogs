use super::{
    ClipAudio, MediaInfo, RenderVideo,
    image::invalid,
    probe::AUDIO,
    render_video::OP,
    tools::{self, Runner},
    video_edits::Timeline,
};
use crate::MediaError;
use std::process::Command;
pub(super) const MIX_RATE: u32 = 48000;
use super::render_audio::SOURCE_FORMAT;

/// Round absolute positions once so fractional samples cannot accumulate across cuts.
pub(super) fn samples(frame: u64, fps: u32) -> Result<u64, MediaError> {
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
    req: &RenderVideo<'_>,
) -> Result<(), MediaError> {
    let fps = req.video.fps;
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
                    .with_local_input_index(i)
                    .at_input(crate::error::InputLocation::Clip(i)),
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
            if let (super::Clip::Video(super::VideoClip { playback, .. }), Some((range, _))) =
                (&req.video.sequence[i].1, &timeline.sources[i])
            {
                graph.push_str(&playback.sound(i, range, length, fps).map_err(|e| {
                    e.with_local_input_index(i)
                        .at_input(crate::error::InputLocation::Clip(i))
                })?);
            }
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
pub(super) fn has_base(audio: ClipAudio<'_>, infos: &[Option<MediaInfo>]) -> bool {
    match audio {
        ClipAudio::Muted => false,
        ClipAudio::Replace(_) => true,
        ClipAudio::Embedded => infos.iter().flatten().any(|m| m.audio().is_some()),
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
    let base = has_base(req.primary_audio(), infos);
    if !base && req.soundtrack().is_none() {
        return Ok((timeline.clip_count(), false));
    }
    let mut input = timeline.clip_count();
    match req.primary_audio() {
        ClipAudio::Embedded if base => embedded(graph, infos, timeline, req)?,
        ClipAudio::Replace(path) => {
            tools::input(cmd, AUDIO, path, OP).map_err(|e| {
                e.with_local_input_index(req.video.sequence.len())
                    .at_input(crate::error::InputLocation::ReplacementAudio)
            })?;
            // A standalone track has its own sample clock. Bound padding by
            // picture time without routing its channels through the stereo mixer.
            if req.soundtrack().is_none() {
                let fps = u128::from(req.video.fps);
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
    let total = samples(timeline.frames, req.video.fps)?;
    if base {
        let label = if req.soundtrack().is_none() {
            "soundtrack"
        } else {
            "baseaudio"
        };
        graph.push_str(&format!("atrim=end_sample={total}[{label}]"));
    }
    if let Some(mix) = req.soundtrack() {
        input = super::render_audio::append(
            r,
            OP,
            mix,
            (cmd, graph),
            input,
            req.video.sequence.len() - timeline.clip_count(),
            Some((total, base)),
        )
        .await?;
    }
    Ok((input, true))
}
