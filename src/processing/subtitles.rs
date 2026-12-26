//! Plain-text subtitle interchange and borrowed, frame-aligned captions.
use super::{Layer, RenderVideo, Request, TextBox, image::invalid, layer::Content};
use crate::MediaError;
use std::{ops::Range, time::Duration};
const OP: &str = "subtitles";
/// Local frame range and UTF-8 text for a single caption.
#[derive(Clone, Debug, PartialEq)]
pub struct Cue<'a> {
    /// Half-open range relative to the parent layer.
    pub frames: Range<u32>,
    /// Caller-owned text.
    pub text: &'a str,
    /// Non-overlapping emphasis intervals relative to the cue.
    pub highlights: &'a [Highlight],
}
/// Colored text spanning complete glyph clusters.
#[derive(Debug, Clone, PartialEq)]
pub struct Highlight {
    /// Cue-local frame interval.
    pub frames: Range<u32>,
    /// Half-open UTF-8 byte span.
    pub bytes: Range<usize>,
    /// Foreground RGB, retaining the text opacity.
    pub color: [u8; 3],
}
impl<'a> Cue<'a> {
    /// Borrow one caption.
    pub fn new(frames: Range<u32>, text: &'a str) -> Self {
        Self {
            frames,
            text,
            highlights: &[],
        }
    }
    /// Use cue-relative colored spans.
    #[must_use]
    pub fn highlights(mut self, value: &'a [Highlight]) -> Self {
        self.highlights = value;
        self
    }
}
impl<'a> Layer<'a> {
    /// Paint a track of ordered, disjoint cues through the shared text renderer.
    pub fn subtitles(cues: &'a [Cue<'a>], style: TextBox<'a>) -> Self {
        Self::new(Content::Subtitles { style, cues })
    }
}
/// Interchange cue with the original timestamp precision.
#[derive(Debug, Clone, PartialEq)]
pub struct TimedCue {
    /// Half-open presentation interval.
    pub time: Range<Duration>,
    /// Plain Unicode text.
    pub text: String,
}
impl TimedCue {
    /// Round both absolute boundaries up to the first frame at or after the time.
    pub fn at_fps(&self, fps: u32) -> Result<Cue<'_>, MediaError> {
        let frame = |d: Duration| {
            u32::try_from((d.as_nanos() * u128::from(fps)).div_ceil(1_000_000_000))
                .map_err(|_| invalid(OP, "cue frame overflow"))
        };
        let range = frame(self.time.start)?..frame(self.time.end)?;
        if range.is_empty() {
            return Err(invalid(OP, "cue collapses at this cadence"));
        }
        Ok(Cue::new(range, &self.text))
    }
}
/// Strict UTF-8 plain text, without positioning tags or inline markup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubtitleFormat {
    /// SubRip.
    Srt,
    /// WebVTT.
    WebVtt,
}
impl SubtitleFormat {
    fn sep(self) -> char {
        if self == Self::Srt { ',' } else { '.' }
    }
    fn timestamp(self, v: &str) -> Option<Duration> {
        let (stamp, ms) = v.split_once(self.sep())?;
        let mut parts = stamp.rsplit(':');
        let s = parts.next()?;
        let m = parts.next()?;
        let h = match parts.next() {
            Some(h) => h,
            None if self == Self::WebVtt => "00",
            None => return None,
        };
        if parts.next().is_some()
            || s.len() != 2
            || m.len() != 2
            || h.len() < 2
            || ms.len() != 3
            || ![s, m, h, ms]
                .iter()
                .all(|v| v.bytes().all(|b| b.is_ascii_digit()))
        {
            return None;
        }
        let h = h.parse::<u64>().ok()?;
        let m = m.parse::<u64>().ok()?;
        let s = s.parse::<u64>().ok()?;
        if s >= 60 || m >= 60 || h > 99999 {
            return None;
        }
        Some(Duration::from_millis(
            (h * 3600 + m * 60 + s) * 1000 + ms.parse::<u64>().ok()?,
        ))
    }
    /// Decode ordered non-overlapping cues. Malformed and styled inputs fail.
    pub fn parse(self, value: &str) -> Result<Vec<TimedCue>, MediaError> {
        if value.len() > 8 * 1024 * 1024 {
            return Err(invalid(OP, "subtitle file exceeds 8 MiB"));
        }
        let s = value.trim_start_matches('\u{feff}').replace("\r\n", "\n");
        let mut lines = s.lines().enumerate().peekable();
        if self == Self::WebVtt
            && (lines.next() != Some((0, "WEBVTT")) || lines.next() != Some((1, "")))
        {
            return Err(invalid(OP, "missing WEBVTT header and blank line"));
        }
        let mut cues = Vec::new();
        let mut end = Duration::ZERO;
        while let Some((line, mut span)) = lines.next() {
            if span.is_empty() {
                continue;
            }
            let err = || {
                invalid(
                    OP,
                    &format!(
                        "malformed subtitle or unsupported styling near line {}",
                        line + 1
                    ),
                )
            };
            if span.bytes().all(|b| b.is_ascii_digit()) {
                span = lines.next().ok_or_else(err)?.1
            }
            let (a, b) = span.split_once(" --> ").ok_or_else(err)?;
            let time = self.timestamp(a).ok_or_else(err)?..self.timestamp(b).ok_or_else(err)?;
            let text = lines
                .by_ref()
                .take_while(|(_, s)| !s.is_empty())
                .map(|(_, s)| s)
                .collect::<Vec<_>>()
                .join("\n");
            if time.is_empty() || time.start < end || !plain(&text) || cues.len() >= 65536 {
                return Err(err());
            }
            end = time.end;
            cues.push(TimedCue { time, text })
        }
        if cues.is_empty() {
            return Err(invalid(OP, "subtitle track is empty"));
        }
        Ok(cues)
    }
    /// Write without rounding timestamps. Requires whole milliseconds.
    pub fn encode(self, cues: &[TimedCue]) -> Result<String, MediaError> {
        Self::validate_cues(cues)?;
        self.encode_validated(cues)
    }

    pub(super) fn validate_cues(cues: &[TimedCue]) -> Result<(), MediaError> {
        if cues.is_empty() || cues.len() > 65536 {
            return Err(invalid(OP, "expected 1 to 65536 cues"));
        }
        let mut end = Duration::ZERO;
        for (i, c) in cues.iter().enumerate() {
            if c.time.is_empty()
                || c.time.start < end
                || !plain(&c.text)
                || c.time.end.as_secs() >= 360000000
                || [c.time.start, c.time.end]
                    .iter()
                    .any(|x| !x.subsec_nanos().is_multiple_of(1_000_000))
            {
                return Err(invalid(
                    OP,
                    &format!("invalid or unrepresentable subtitle {i}"),
                ));
            }
            end = c.time.end;
        }
        Ok(())
    }

    /// Serialize an unchanged cue slice already checked by request validation.
    pub(super) fn encode_validated(self, cues: &[TimedCue]) -> Result<String, MediaError> {
        let stamp = |d: Duration| {
            format!(
                "{:02}:{:02}:{:02}{}{:03}",
                d.as_secs() / 3600,
                d.as_secs() / 60 % 60,
                d.as_secs() % 60,
                self.sep(),
                d.subsec_millis()
            )
        };
        let mut out = if self == Self::Srt {
            String::new()
        } else {
            "WEBVTT\n\n".into()
        };
        for (i, c) in cues.iter().enumerate() {
            out.push_str(&format!(
                "{}\n{} --> {}\n{}\n\n",
                i + 1,
                stamp(c.time.start),
                stamp(c.time.end),
                c.text
            ));
            if out.len() > 8 * 1024 * 1024 {
                return Err(invalid(OP, "subtitle data exceeds 8 MiB"));
            }
        }
        Ok(out)
    }
}

fn plain(s: &str) -> bool {
    !s.trim().is_empty()
        && s.len() <= 65536
        && !s.starts_with('\n')
        && !s.ends_with('\n')
        && !s.contains("\n\n")
        && !s.contains(['<', '>', '\r', '\0'])
        && !s.contains("{\\")
}

use super::{Stage, diagnostic::io_error, still_codec};
use std::path::{Path, PathBuf};
fn timing(starts: &[u32], base: usize) -> String {
    if starts.len() == 1 {
        return starts[0].to_string();
    }
    let n = starts.len() / 2;
    format!(
        "if(lt(N,{}),{},{})",
        base + n,
        timing(&starts[..n], base),
        timing(&starts[n..], base + n)
    )
}
const MAX_BYTES: u64 = 512 * 1024 * 1024;

/// Validate the entire script before visibility can eliminate the layer.
pub(super) fn validate_structure(layer: &Layer<'_>, layer_index: usize) -> Result<(), MediaError> {
    let Content::Subtitles { cues, .. } = layer.content else {
        return Ok(());
    };
    if cues.is_empty()
        || cues.len() > 4096
        || layer.get_sizing() != super::Sizing::Natural
        || layer.mask.is_some()
        || layer.radius != 0
    {
        return Err(invalid(
            RenderVideo::OPERATION,
            "subtitles require 1 to 4096 cues and TextBox geometry",
        )
        .at_input(crate::error::InputLocation::Layer(layer_index)));
    }
    let mut end = 0;
    let mut changes = 0;
    for (ordinal, cue) in cues.iter().enumerate() {
        let bad_cue = |message| {
            invalid(
                RenderVideo::OPERATION,
                &format!("{message} at cue {ordinal}"),
            )
            .at_input(crate::error::InputLocation::Cue {
                layer: layer_index,
                cue: ordinal,
            })
        };
        if cue.frames.is_empty() || cue.frames.start < end || cue.highlights.len() > 256 {
            return Err(bad_cue("invalid timing or excessive cue changes"));
        }
        changes += usize::from(cue.frames.start > end);
        end = cue.frames.end;
        let mut last = 0;
        for mark in cue.highlights {
            if mark.frames.start < last
                || mark.frames.is_empty()
                || mark.frames.end > end - cue.frames.start
                || mark.bytes.is_empty()
                || cue.text.get(mark.bytes.clone()).is_none()
            {
                return Err(bad_cue("invalid highlight range"));
            }
            changes += 1 + usize::from(mark.frames.start > last);
            last = mark.frames.end;
        }
        changes += usize::from(last < end - cue.frames.start);
        if changes > 4096 {
            return Err(bad_cue("excessive cue changes"));
        }
    }
    Ok(())
}

pub(super) fn validate_bounds(
    layer: &Layer<'_>,
    canvas: (u32, u32),
    length: u32,
    index: usize,
) -> Result<(), MediaError> {
    if let Content::Subtitles { style, cues } = layer.content {
        for (ordinal, cue) in cues.iter().enumerate() {
            let location = crate::error::InputLocation::Cue {
                layer: index,
                cue: ordinal,
            };
            if cue.frames.end > length {
                return Err(invalid(
                    RenderVideo::OPERATION,
                    &format!("cue {ordinal} exceeds the active interval"),
                )
                .at_input(location));
            }
            super::text_layout::resolve_box(
                cue.text,
                style,
                Some(canvas),
                RenderVideo::OPERATION,
                ordinal,
            )
            .map_err(|error| error.at_input(location))?;
        }
    }
    Ok(())
}

/// Only cues smaller than the common track bounds need padding.
/// Keep the raster memory independent of the number of cues.
pub(super) async fn stage(
    layer: &Layer<'_>,
    staging: &Path,
    i: usize,
    canvas: (u32, u32),
    len: u32,
    fps: u32,
) -> Result<(PathBuf, String, (u32, u32)), MediaError> {
    let Content::Subtitles { style, cues } = layer.content else {
        return Err(invalid(OP, "expected a subtitle layer"));
    };
    let dir = staging.with_file_name(format!("track{i}"));
    tokio::fs::create_dir(&dir)
        .await
        .map_err(|e| io_error(OP, Stage::Render, e))?;
    let mut starts = Vec::new();
    let mut rasters = Vec::new();
    let mut end = 0;
    let mut bytes = 0u64;
    let mut bounds = (0, 0);
    for (ordinal, cue) in cues.iter().enumerate() {
        if cue.frames.start > end {
            starts.push(end);
            rasters.push(None);
        }
        end = cue.frames.end;
        let path = dir.clone();
        let mut n = starts.len();
        let transform = layer.transform;
        let mut remaining = MAX_BYTES - bytes;
        let changes = super::text_layout::caption(cue, style, canvas, i, move |raster| {
            let error = |e| still_codec::failure(OP, Stage::Render, Some(i), e);
            let raster = transform.apply(raster).map_err(error)?;
            let dest = path.join(format!("{n:04}.png"));
            raster.save(&dest).map_err(error)?;
            let size = std::fs::metadata(dest)
                .map_err(|e| io_error(OP, Stage::Render, e))?
                .len();
            remaining = remaining
                .checked_sub(size)
                .ok_or_else(|| invalid(OP, "subtitle scratch exceeds 512 MiB"))?;
            n += 1;
            Ok((raster.dimensions(), size))
        })
        .await
        .map_err(|e| {
            cue_error(ordinal, e).at_input(crate::error::InputLocation::Cue {
                layer: i,
                cue: ordinal,
            })
        })?;
        for (frame, (size, cost)) in changes {
            starts.push(frame);
            bytes += cost;
            bounds = (bounds.0.max(size.0), bounds.1.max(size.1));
            rasters.push(Some((size, cost)));
        }
    }
    if end < len {
        starts.push(end);
        rasters.push(None);
    }
    starts.push(len);
    rasters.push(None);
    let (anchor, _) = layer.anchor_offset();
    let pattern = dir.join("%04d.png");
    pad_track(dir, rasters, bytes, i, anchor, canvas, bounds).await?;
    let times = timing(&starts, 0);
    Ok((
        pattern,
        format!(
            "format=gbrap,settb=1/{fps},setpts='{times}',fps={fps}:eof_action=pass,tpad=stop={len}:stop_mode=clone,trim=end_frame={len},colorchannelmixer=aa={}",
            layer.opacity
        ),
        bounds,
    ))
}

type Raster = ((u32, u32), u64);

/// Anchor each cue against the original canvas so odd widths keep their pixel alignment.
async fn pad_track(
    dir: PathBuf,
    rasters: Vec<Option<Raster>>,
    mut bytes: u64,
    i: usize,
    anchor: super::Anchor,
    canvas: (u32, u32),
    bounds: (u32, u32),
) -> Result<(), MediaError> {
    let origin = anchor.position(canvas, bounds);
    still_codec::blocking(OP, Stage::Render, Some(i), move || {
        let (w, h) = bounds;
        still_codec::buffer_limit(w, h, 4)?;
        let blank = dir.join("blank.png");
        image::RgbaImage::new(w, h).save(&blank)?;
        bytes += std::fs::metadata(&blank)?.len();
        for (n, entry) in rasters.into_iter().enumerate() {
            let dest = dir.join(format!("{n:04}.png"));
            match entry {
                None => std::fs::hard_link(&blank, dest)?,
                Some((size, cost)) if size != bounds => {
                    let pixels = image::open(&dest)?.into_rgba8();
                    let mut pad = image::RgbaImage::new(w, h);
                    let (x, y) = anchor.position(canvas, size);
                    image::imageops::replace(&mut pad, &pixels, x - origin.0, y - origin.1);
                    pad.save(&dest)?;
                    bytes = bytes - cost + std::fs::metadata(dest)?.len();
                }
                Some(_) => {}
            }
            if bytes > MAX_BYTES {
                return Ok(false);
            }
        }
        Ok(true)
    })
    .await?
    .then_some(())
    .ok_or_else(|| invalid(OP, "subtitle scratch exceeds 512 MiB"))
}

/// Validate cue shaping before discarding a fully invisible track.
pub(super) async fn validate_invisible(
    layer: &Layer<'_>,
    canvas: (u32, u32),
    index: usize,
) -> Result<(), MediaError> {
    if let Content::Subtitles { style, cues } = layer.content {
        for (ordinal, cue) in cues.iter().enumerate() {
            super::text_layout::validate_caption(cue, style, canvas, index)
                .await
                .map_err(|e| {
                    cue_error(ordinal, e).at_input(crate::error::InputLocation::Cue {
                        layer: index,
                        cue: ordinal,
                    })
                })?;
        }
    }
    Ok(())
}

fn cue_error(ordinal: usize, e: MediaError) -> MediaError {
    let diagnostic = e
        .diagnostic()
        .cloned()
        .unwrap_or_else(|| super::Diagnostic::new(Stage::Render, super::Issue::InvalidMedia));
    diagnostic
        .error(
            RenderVideo::OPERATION,
            format!("subtitle cue {ordinal}: {e}"),
        )
        .with_source(e)
}

/// A selectable plain-text track borrowing the original timed cues.
#[derive(Debug, Clone, Copy)]
pub struct SubtitleTrack<'a> {
    language: &'a str,
    cues: &'a [TimedCue],
}
impl<'a> SubtitleTrack<'a> {
    /// Constructs a track. Execution checks the lowercase three-letter tag and cue bounds.
    pub fn new(language: &'a str, cues: &'a [TimedCue]) -> Self {
        Self { language, cues }
    }
    /// Returns the language tag.
    pub fn language(&self) -> &'a str {
        self.language
    }
    /// Borrows all timed cues at their original precision.
    pub fn cues(&self) -> &'a [TimedCue] {
        self.cues
    }
}
