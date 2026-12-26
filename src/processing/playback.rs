//! Clip-local edits applied to normalized frames and aligned sound.
use super::{
    Clip,
    image::invalid,
    render_video::OP,
    video_audio::{MIX_RATE, samples},
};
use crate::MediaError;
/// Playback applied to the selected input before transitions.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
#[non_exhaustive]
pub enum Playback {
    /// Play the selection once.
    #[default]
    Original,
    /// Retain the selection in reverse order.
    Reverse,
    /// Multiply playback rate, preserving pitch.
    Speed {
        /// Positive rate.
        factor: f64,
    },
    /// Retime to a positive frame count.
    Fit {
        /// Target length.
        frames: u32,
    },
    /// Insert copies of a frame with silence.
    Freeze {
        /// Position relative to the selection.
        at: u32,
        /// Number of additional frames.
        extra_frames: u32,
    },
    /// Repeat until the requested length.
    Repeat {
        /// Target length.
        frames: u32,
    },
    /// Alternate directions without duplicating the turning frames.
    PingPong {
        /// Target length.
        frames: u32,
    },
    /// Crossfade the end into the beginning and repeat the shortened cycle.
    Seamless {
        /// Target length.
        frames: u32,
        /// Number of frames in each overlap.
        overlap_frames: u32,
    },
}
impl Clip<'_> {
    /// Select an exact half-open range on the normalized source clock.
    pub fn with_trim(mut self, range: std::ops::Range<u32>) -> Self {
        match &mut self {
            Self::Video { trim, .. } | Self::Image { trim, .. } => *trim = Some(range),
        }
        self
    }
    /// Select playback for a moving source. Stills use their explicit duration.
    pub fn with_playback(mut self, value: Playback) -> Self {
        match &mut self {
            Self::Video { playback, .. } | Self::Image { playback, .. } => *playback = value,
        }
        self
    }
    pub(super) fn edited(&self) -> bool {
        matches!(self,Self::Video{trim,playback,crops,..} if trim.is_some()||*playback!=Playback::Original||crops.is_some())
    }
    pub(super) fn validate(&self) -> Result<(), MediaError> {
        match self {
            Self::Image {
                frames,
                trim,
                playback,
                ..
            } if *frames == 0
                || *frames > i32::MAX as u32
                || trim.is_some()
                || *playback != Playback::Original =>
            {
                Err(invalid(
                    OP,
                    "stills require positive frame counts and cannot use video playback controls",
                ))
            }
            Self::Video {
                trim,
                playback,
                crops,
                ..
            } => {
                if trim.as_ref().is_some_and(|r| r.is_empty())
                    || crops
                        .as_ref()
                        .is_some_and(|(a, b)| [a, b].iter().any(|c| c.width == 0 || c.height == 0))
                {
                    return Err(invalid(OP, "invalid source selection or camera bounds"));
                }
                match playback {
                    Playback::Fit { frames: 0 }
                    | Playback::Freeze {
                        extra_frames: 0, ..
                    }
                    | Playback::Repeat { frames: 0 }
                    | Playback::Seamless { frames: 0, .. }
                    | Playback::Seamless {
                        overlap_frames: 0, ..
                    }
                    | Playback::PingPong { frames: 0 } => {
                        Err(invalid(OP, "playback requires positive lengths"))
                    }
                    Playback::Speed { factor } if !factor.is_finite() || *factor <= 0. => {
                        Err(invalid(OP, "playback speed must be finite and positive"))
                    }
                    _ => Ok(()),
                }
            }
            _ => Ok(()),
        }
    }
}
impl Playback {
    pub(super) fn length(self, n: u64, pixels: u64, fps: u32) -> Result<u64, MediaError> {
        use Playback::*;
        if matches!(
            self,
            Reverse | PingPong { .. } | Repeat { .. } | Seamless { .. }
        ) && (n.saturating_mul(pixels) > 32 * 1024 * 1024 || n > 120 * u64::from(fps))
        {
            return Err(invalid(
                OP,
                "buffered playback exceeds 32 megapixels or 120 seconds per selection",
            ));
        }
        let target = match self {
            Original | Reverse => n,
            Speed { factor } => (n as f64 / factor).round() as u64,
            Freeze { at, extra_frames } if u64::from(at) < n => {
                n.saturating_add(extra_frames.into())
            }
            Seamless { overlap_frames, .. } if 2 * u64::from(overlap_frames) > n => 0,
            PingPong { .. } if n < 2 => 0,
            Fit { frames } | Repeat { frames } | PingPong { frames } | Seamless { frames, .. } => {
                frames.into()
            }
            _ => 0,
        };
        if n == 0 || target == 0 || target > i32::MAX as u64 {
            return Err(invalid(
                OP,
                "invalid playback length, freeze frame or loop overlap",
            ));
        }
        Ok(target)
    }
    /// Both paths start after cadence normalization, before fitting to the canvas.
    pub(super) fn picture(
        self,
        i: usize,
        range: &std::ops::Range<u64>,
        out: u64,
        fps: u32,
    ) -> String {
        let (a, b) = (range.start, range.end);
        let n = b - a;
        let mut s = format!(",trim=start_frame={a}:end_frame={b},settb=1/{fps},setpts=N");
        let tail = match self {
            Self::Original => String::new(),
            Self::Reverse => ",reverse".into(),
            Self::Speed { .. } | Self::Fit { .. } => format!(
                ",setpts=ceil(N*{out}/{n}),fps={fps}:round=up,tpad=stop_mode=clone:stop={out}"
            ),
            Self::Repeat { .. } => format!(",loop=loop=-1:size={n}"),
            Self::Freeze { at, extra_frames } => {
                format!(",loop=loop={extra_frames}:size=1:start={}", at + 1)
            }
            Self::PingPong { .. } if n == 2 => ",loop=loop=-1:size=2".into(),
            Self::PingPong { .. } => format!(
                ",split=2[f{i}][r{i}];[r{i}]trim=start_frame=1:end_frame={},reverse,setpts=N[rv{i}];[f{i}][rv{i}]concat=n=2:v=1:a=0,loop=loop=-1:size={}",
                n - 1,
                2 * n - 2
            ),
            Self::Seamless {
                overlap_frames: k, ..
            } => {
                let cycle = n - u64::from(k);
                let d = k + 1;
                if u64::from(k) == cycle {
                    format!(
                        ",split=2[f{i}][r{i}];[f{i}]trim=end_frame={k}[h{i}];[r{i}]trim=start_frame={cycle},setpts=N[t{i}];[t{i}][h{i}]blend=shortest=1:all_expr='A*(1-N/{d})+B*N/{d}',loop=loop=-1:size={cycle}"
                    )
                } else {
                    format!(
                        ",split=3[f{i}][r{i}][b{i}];[f{i}]trim=end_frame={k}[h{i}];[r{i}]trim=start_frame={cycle},setpts=N[t{i}];[t{i}][h{i}]blend=shortest=1:all_expr='A*(1-N/{d})+B*N/{d}'[s{i}];[b{i}]trim=start_frame={k}:end_frame={cycle},setpts=N[mid{i}];[mid{i}][s{i}]concat=n=2:v=1:a=0,loop=loop=-1:size={cycle}"
                    )
                }
            }
        };
        s.push_str(&tail);
        s.push_str(&format!(",trim=end_frame={out},settb=1/{fps},setpts=N"));
        s
    }
    pub(super) fn sound(
        self,
        i: usize,
        range: &std::ops::Range<u64>,
        out: u64,
        fps: u32,
    ) -> Result<String, MediaError> {
        let pos =
            |k| Ok::<u64, MediaError>(samples(range.start + k, fps)? - samples(range.start, fps)?);
        let frames = range.end - range.start;
        let n = pos(frames)?;
        if n == 0 {
            return Err(invalid(OP, "audio interval is shorter than one sample"));
        }
        let mut s = format!(
            "atrim=start_sample={}:end_sample={},asetpts=N/SR/TB,",
            samples(range.start, fps)?,
            samples(range.end, fps)?
        );
        match self {
            Self::Original => {}
            Self::Reverse => s.push_str("areverse,"),
            Self::Speed { .. } | Self::Fit { .. } => {
                let mut factor = n as f64 / out as f64;
                while factor > 2. {
                    s.push_str("atempo=2,");
                    factor /= 2.
                }
                while factor < 0.5 {
                    s.push_str("atempo=0.5,");
                    factor *= 2.
                }
                s.push_str(&format!("atempo={factor},"));
            }
            Self::Freeze { at, extra_frames } => {
                let cut = pos(u64::from(at) + 1)?;
                let gap = samples(extra_frames.into(), fps)?;
                if cut < n {
                    s.push_str(&format!("asplit=2[af{i}][ar{i}];[af{i}]atrim=end_sample={cut},apad=pad_len={gap}[ah{i}];[ar{i}]atrim=start_sample={cut},asetpts=N/SR/TB[at{i}];[ah{i}][at{i}]concat=n=2:v=0:a=1,"))
                }
            }
            Self::Repeat { .. } => repeat_sound(&mut s, n, frames, fps)?,
            Self::PingPong { .. } => {
                let (a, b) = (pos(1)?, pos(frames - 1)?);
                if a < b {
                    s.push_str(&format!("asplit=2[af{i}][ar{i}];[ar{i}]atrim=start_sample={a}:end_sample={b},areverse,asetpts=N/SR/TB[at{i}];[af{i}][at{i}]concat=n=2:v=0:a=1,"))
                }
                repeat_sound(&mut s, n + b - a, 2 * (frames - 1), fps)?;
            }
            Self::Seamless { overlap_frames, .. } => {
                // Exactly half a selection can round up to more than half of an odd sample count.
                let k = pos(overlap_frames.into())?.min(n / 2);
                if k == 0 {
                    return Err(invalid(OP, "invalid audio loop overlap"));
                }
                s.push_str(&format!("asplit=2[af{i}][ar{i}];[af{i}]atrim=start_sample={k},asetpts=N/SR/TB[ah{i}];[ar{i}]atrim=end_sample={k}[at{i}];[ah{i}][at{i}]acrossfade=ns={k},"));
                repeat_sound(&mut s, n - k, frames - u64::from(overlap_frames), fps)?;
            }
        }
        s.push_str("apad,");
        Ok(s)
    }
}

/// Repeating a rounded sample count accumulates error at fractional cadences.
/// Resample the continuous loop once using the exact ratio of its two clocks.
/// Integral periods stay on the original bit-exact path.
fn repeat_sound(graph: &mut String, count: u64, frames: u64, fps: u32) -> Result<(), MediaError> {
    graph.push_str(&format!("aloop=loop=-1:size={count},"));
    let source = count * u64::from(fps);
    let target = frames * u64::from(MIX_RATE);
    if source == target {
        return Ok(());
    }
    let (mut a, mut b) = (source, target);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    // Keep the equivalent rates near the mix rate where possible.
    let scale = u64::from(MIX_RATE).div_ceil(target / a);
    let input = source / a * scale;
    let output = target / a * scale;
    if input.max(output) > i32::MAX as u64 {
        return Err(invalid(
            OP,
            "audio loop clock exceeds the resampler rate limit",
        ));
    }
    graph.push_str(&format!(
        "asetpts=N/SR/TB,asetrate={input},aresample={output},asetrate={MIX_RATE},asetpts=N/SR/TB,"
    ));
    Ok(())
}
