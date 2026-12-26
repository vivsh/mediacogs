//! Frame-based transitions and effects on normalized picture clips.
use super::{
    Clip, ClipTiming, Layer, MediaInfo, RenderVideo, Stage, Tool,
    image::invalid,
    probe,
    tools::{self, Runner},
    video_audio,
};
use crate::MediaError;
use std::path::Path;

/// Direction of incoming movement.
#[derive(Clone, Copy, Debug)]
pub enum Direction {
    /// Toward the left.
    Left,
    /// Toward the right.
    Right,
    /// Toward the top.
    Up,
    /// Toward the bottom.
    Down,
}
/// How two adjacent video clips join.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub enum Transition {
    /// Fade through an RGB color.
    FadeThrough {
        /// Length in frames.
        frames: u32,
        /// Midpoint color.
        color: [u8; 3],
    },
    /// Move the incoming picture over the outgoing one.
    Slide {
        /// Positive overlap.
        frames: u32,
        /// Direction of travel.
        direction: Direction,
    },
    /// Move both pictures together.
    Push {
        /// Positive overlap.
        frames: u32,
        /// Direction of travel.
        direction: Direction,
    },
    /// Move the reveal edge over two stationary pictures.
    Wipe {
        /// Positive overlap.
        frames: u32,
        /// Direction of travel.
        direction: Direction,
    },

    /// Overlaps adjacent clips for this many frames and blends their pictures.
    Dissolve {
        /// Positive number of overlapping frames.
        frames: u32,
    },
}

impl Transition {
    pub(super) fn frames(self) -> u32 {
        match self {
            Self::FadeThrough { frames, .. }
            | Self::Dissolve { frames }
            | Self::Slide { frames, .. }
            | Self::Wipe { frames, .. }
            | Self::Push { frames, .. } => frames,
        }
    }
    fn join(self, g: &mut String, i: usize, fps: u32) {
        let next = i + 1;
        let n = self.frames();
        let d = u64::from(n) + 1;
        match self {
            Self::Dissolve { .. } => g.push_str(&format!(
                "[tail{i}][head{next}]blend=shortest=1:all_expr='A*(1-N/{d})+B*N/{d}'[blend{next}];"
            )),
            Self::FadeThrough {
                color: [r, green, b],
                ..
            } => {
                let y =
                    16. + (65.481 * r as f64 + 128.553 * green as f64 + 24.966 * b as f64) / 255.;
                let u =
                    128. + (-37.797 * r as f64 - 74.203 * green as f64 + 112. * b as f64) / 255.;
                let v = 128. + (112. * r as f64 - 93.786 * green as f64 - 18.214 * b as f64) / 255.;
                let plane = |c: f64| {
                    format!("A*max(0,1-2*N/{d})+B*max(0,2*N/{d}-1)+{c}*(1-abs(2*N/{d}-1))")
                };
                g.push_str(&format!("[tail{i}][head{next}]blend=shortest=1:c0_expr='{}':c1_expr='{}':c2_expr='{}'[blend{next}];",plane(y),plane(u),plane(v)));
            }
            Self::Wipe { direction, .. }
            | Self::Slide { direction, .. }
            | Self::Push { direction, .. } => {
                let dir = match direction {
                    Direction::Left => "left",
                    Direction::Right => "right",
                    Direction::Up => "up",
                    Direction::Down => "down",
                };
                let mode = match self {
                    Self::Wipe { .. } => "wipe",
                    Self::Slide { .. } => "cover",
                    _ => "slide",
                };
                let us = (d * 1_000_000 + u64::from(fps) / 2) / u64::from(fps);
                g.push_str(&format!("[tail{i}]tpad=start=1:start_mode=clone,settb=1/{fps},setpts=N[xo{i}];[head{next}]tpad=start=1:start_mode=clone,settb=1/{fps},setpts=N[xi{i}];[xo{i}][xi{i}]xfade=transition={mode}{dir}:duration={us}us,trim=start_frame=1:end_frame={d},setpts=PTS-STARTPTS[blend{next}];"));
            }
        }
    }

    /// Blends the end of a clip with the opening of the next clip for the given frame count.
    pub fn dissolve(frames: u32) -> Self {
        Self::Dissolve { frames }
    }
}

type Selection = (std::ops::Range<u64>, (u32, u32));

/// Resolved footage lengths after cadence conversion, with non-overlapping transition regions.
pub(super) struct Timeline {
    pub(super) sources: Vec<Option<Selection>>,
    pub(super) lengths: Vec<u64>,
    pub(super) overlaps: Vec<u64>,
    pub(super) frames: u64,
}

/// Straight cuts and static branding without sound need no frame-counting pass.
fn needs_clock(req: &RenderVideo<'_>, infos: &[Option<MediaInfo>]) -> bool {
    let plan = req.video;
    req.output.encoding() != Some(super::VideoEncoding::default())
        || plan.sequence.iter().any(|(_, clip)| clip.edited())
        || !plan.subtitles.is_empty()
        || req.soundtrack().is_some()
        || video_audio::has_base(req.primary_audio(), infos)
        || plan.timing == ClipTiming::Duration
        || plan.limit.is_some()
        || plan.has_transitions()
        || !plan.effects.is_empty()
        || infos.iter().any(Option::is_none)
        || plan.layers.iter().any(Layer::needs_clock)
}

impl Timeline {
    /// Probe only the contributing prefix when capped. Dissolves require both
    /// adjacent lengths for validation. Final-picture fades only need the capped length.
    pub(super) async fn plan(
        runner: &impl Runner,
        op: &'static str,
        req: &RenderVideo<'_>,
        limit: Option<u64>,
    ) -> Result<(Option<Self>, Vec<Option<MediaInfo>>), MediaError> {
        let plan = req.video;
        let paths = &plan.sequence;
        let fps = plan.fps;
        let count_limit = limit.filter(|_| !plan.has_transitions());
        let overlaps: Vec<_> = paths
            .iter()
            .skip(1)
            .map(|(transition, _)| transition.map_or(0, |t| u64::from(t.frames())))
            .collect();
        let probe_clip = async |i: usize| {
            let Clip::Video(super::VideoClip { path, .. }) = &paths[i].1 else {
                return Ok(None);
            };
            let info = probe::clip_info(runner, path, op, !plan.layers.is_empty())
                .await
                .map_err(|e| {
                    e.with_local_input_index(i)
                        .at_input(crate::error::InputLocation::Clip(i))
                })?;
            if info.picture().is_none() {
                return Err(invalid(op, "clip is missing a picture")
                    .with_local_input_index(i)
                    .at_input(crate::error::InputLocation::Clip(i)));
            }
            Ok(Some(info))
        };
        let mut infos = Vec::new();
        if count_limit.is_none() {
            for i in 0..paths.len() {
                infos.push(probe_clip(i).await?);
            }
            if !needs_clock(req, &infos) {
                return Ok((None, infos));
            }
        }
        let cadence = format!("setpts=PTS-STARTPTS,fps={fps}");
        let mut lengths = Vec::with_capacity(paths.len());
        let mut sources = Vec::new();
        let mut total = 0u64;
        for (i, (_, path)) in paths.iter().enumerate() {
            if count_limit.is_some() {
                infos.push(probe_clip(i).await?);
            }
            let mut source = None;
            let frames = match path {
                Clip::Video(super::VideoClip {
                    path: input,
                    trim,
                    playback,
                    crops,
                }) if path.edited() => {
                    let raster = infos[i]
                        .as_ref()
                        .and_then(|v| v.picture())
                        .and_then(|p| p.canvas)
                        .ok_or_else(|| {
                            invalid(op, "missing source geometry")
                                .with_local_input_index(i)
                                .at_input(crate::error::InputLocation::Clip(i))
                        })?;
                    let n = count_filtered(
                        runner,
                        op,
                        input,
                        &cadence,
                        trim.as_ref().map(|t| u64::from(t.end)),
                    )
                    .await
                    .map_err(|e| {
                        e.with_local_input_index(i)
                            .at_input(crate::error::InputLocation::Clip(i))
                    })?;
                    let window = trim
                        .as_ref()
                        .map_or(0..n, |t| u64::from(t.start)..u64::from(t.end));
                    if window.end > n {
                        return Err(invalid(op, "requested trim exceeds decoded source")
                            .with_local_input_index(i)
                            .at_input(crate::error::InputLocation::Clip(i)));
                    }
                    let length = playback
                        .length(
                            window.end - window.start,
                            u64::from(raster.width) * u64::from(raster.height),
                            fps,
                        )
                        .map_err(|e| {
                            e.with_local_input_index(i)
                                .at_input(crate::error::InputLocation::Clip(i))
                        })?;
                    let geometry = if crops.is_some() {
                        super::video_composition::display_size(runner, input, op)
                            .await
                            .map_err(|e| {
                                e.with_local_input_index(i)
                                    .at_input(crate::error::InputLocation::Clip(i))
                            })?
                    } else {
                        (raster.width, raster.height)
                    };
                    source = Some((window, geometry));
                    length
                }

                Clip::Still(super::Still { frames, .. }) => u64::from(*frames),
                Clip::Video(_) if plan.timing == ClipTiming::Duration => u64::from(
                    infos[i]
                        .as_ref()
                        .ok_or_else(|| invalid(op, "missing video metadata"))?
                        .duration_frames(fps)
                        .map_err(|e| {
                            e.with_local_input_index(i)
                                .at_input(crate::error::InputLocation::Clip(i))
                        })?,
                ),
                Clip::Video(super::VideoClip { path, .. }) => {
                    count_filtered(runner, op, path, &cadence, count_limit.map(|n| n - total))
                        .await
                        .map_err(|e| {
                            e.with_local_input_index(i)
                                .at_input(crate::error::InputLocation::Clip(i))
                        })?
                }
            };
            let (head, tail) = adjacent(&overlaps, i);
            if frames < head + tail {
                return Err(invalid(op, "transitions exceed the available clip frames")
                    .with_local_input_index(i)
                    .at_input(crate::error::InputLocation::Clip(i)));
            }
            total = total
                .checked_add(frames - head)
                .ok_or_else(|| invalid(op, "output frame count overflow"))?;
            lengths.push(frames);
            sources.push(source);
            if count_limit.is_some_and(|limit| total >= limit) {
                break;
            }
        }
        if let Some(limit) = limit {
            total = total.min(limit);
        }
        for (index, (_, effect)) in plan.effects.iter().enumerate() {
            let (super::Effect::FadeIn { frames } | super::Effect::FadeOut { frames }) = *effect
            else {
                continue;
            };
            if u64::from(frames) > total || total > i32::MAX as u64 {
                return Err(invalid(op, "fade must fit inside the output frame range")
                    .at_input(crate::error::InputLocation::Effect(index)));
            }
        }
        Ok((
            Some(Self {
                sources,
                lengths,
                overlaps,
                frames: total,
            }),
            infos,
        ))
    }

    pub(super) fn clip_count(&self) -> usize {
        self.lengths.len()
    }

    /// Separates disjoint clip regions, blends each overlap, and joins them on the output clock.
    pub(super) fn append_picture(
        &self,
        graph: &mut String,
        fps: u32,
        sequence: &[(Option<Transition>, Clip<'_>)],
    ) {
        let mut parts = Vec::new();
        for (i, &length) in self.lengths.iter().enumerate() {
            let (head, tail) = adjacent(&self.overlaps, i);
            let mut slices = Vec::new();
            if head > 0 {
                slices.push((0, head, format!("head{i}")));
                parts.push(format!("blend{i}"));
            }
            if head < length - tail {
                let body = format!("body{i}");
                slices.push((head, length - tail, body.clone()));
                parts.push(body);
            }
            if tail > 0 {
                slices.push((length - tail, length, format!("tail{i}")));
            }
            append_slices(graph, i, &slices);
        }
        for (i, (transition, _)) in sequence.iter().enumerate().skip(1) {
            if let Some(t) = transition {
                t.join(graph, i - 1, fps);
            }
        }
        for part in &parts {
            graph.push_str(&format!("[{part}]"));
        }
        graph.push_str(&format!(
            "concat=n={}:v=1:a=0,trim=end_frame={},settb=1/{fps},setpts=N[picture]",
            parts.len(),
            self.frames
        ));
    }
}

fn adjacent(overlaps: &[u64], index: usize) -> (u64, u64) {
    let head = index
        .checked_sub(1)
        .and_then(|i| overlaps.get(i))
        .copied()
        .unwrap_or(0);
    (head, overlaps.get(index).copied().unwrap_or(0))
}

/// Sends each nonempty range to a separate pad and resets its presentation timestamps.
fn append_slices(graph: &mut String, index: usize, slices: &[(u64, u64, String)]) {
    if slices.len() > 1 {
        graph.push_str(&format!("[c{index}]split={}", slices.len()));
        for part in 0..slices.len() {
            graph.push_str(&format!("[c{index}p{part}]"));
        }
        graph.push(';');
    }
    for (part, (start, end, label)) in slices.iter().enumerate() {
        let input = if slices.len() == 1 {
            format!("c{index}")
        } else {
            format!("c{index}p{part}")
        };
        graph.push_str(&format!(
            "[{input}]trim=start_frame={start}:end_frame={end},setpts=PTS-STARTPTS[{label}];"
        ));
    }
}

/// Uses the supplied render cadence filter and reads the final FFmpeg progress count.
pub(super) async fn count_filtered(
    runner: &impl Runner,
    op: &'static str,
    path: &Path,
    filter: &str,
    cap: Option<u64>,
) -> Result<u64, MediaError> {
    let mut cmd = tools::command(Tool::Ffmpeg);
    cmd.args(["-nostats", "-stats_period", "3600", "-progress", "pipe:1"]);
    tools::input(&mut cmd, tools::VIDEO, path, op)?;
    cmd.args(["-map", "0:V:0", "-vf"]).arg(filter);
    if let Some(cap) = cap {
        cmd.arg("-frames:v").arg(cap.to_string());
    }
    cmd.args(["-fps_mode", "passthrough", "-f", "null", "-"]);
    let out = runner
        .run(op, Stage::Probe, Tool::Ffmpeg, cmd, 16 * 1024)
        .await?;
    tools::progress_value(&out, op, "frame=")
}
