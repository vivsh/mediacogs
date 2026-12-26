//! Streaming RGB composition on the existing output picture clock.
use super::{
    Framing, Layer, Mask, MaskChannel, MediaProcessor, Rect, Stage, Tool,
    image::{invalid, size},
    layer::{self, Content},
    still, still_codec,
    tools::{self, Runner},
    video_edits::count_filtered,
};
use crate::MediaError;
use serde::Deserialize;
use std::{ops::Range, path::Path, process::Command};

#[derive(Deserialize)]
pub(super) struct Picture {
    codec_name: Option<String>,
    #[serde(default)]
    tags: std::collections::BTreeMap<String, String>,
    width: u32,
    height: u32,
    pix_fmt: Option<String>,
    sample_aspect_ratio: Option<String>,
    color_transfer: Option<String>,
    #[serde(default)]
    side_data_list: Vec<SideData>,
}
#[derive(Deserialize)]
struct SideData {
    rotation: Option<f64>,
}
#[derive(Deserialize)]
struct Streams {
    streams: Vec<Picture>,
}

pub(super) async fn picture(
    runner: &impl Runner,
    op: &'static str,
    path: &Path,
) -> Result<Picture, MediaError> {
    let mut cmd = tools::command(Tool::Ffprobe);
    cmd.args([
        "-select_streams",
        "V:0",
        "-show_entries",
        "stream=codec_name,width,height,pix_fmt,sample_aspect_ratio,color_transfer:stream_tags=alpha_mode:stream_side_data=rotation",
        "-of",
        "json",
    ]);
    tools::input(&mut cmd, tools::VIDEO, path, op)?;
    let report = runner
        .run(op, Stage::Probe, Tool::Ffprobe, cmd, 16384)
        .await?;
    let parsed: Streams = serde_json::from_slice(&report).map_err(|e| {
        super::probe::bad(op, "invalid layer picture metadata").with_source(MediaError::new(
            crate::ErrorKind::Deserialize,
            e.to_string(),
        ))
    })?;
    let p = parsed
        .streams
        .into_iter()
        .next()
        .ok_or_else(|| invalid(op, "composition input has no primary picture"))?;
    super::probe::check_sdr(p.color_transfer.as_deref(), op)?;
    Ok(p)
}
impl Picture {
    fn vp9_alpha(&self) -> bool {
        self.codec_name.as_deref() == Some("vp9")
            && self
                .tags
                .iter()
                .any(|(name, value)| name.eq_ignore_ascii_case("alpha_mode") && value == "1")
    }
    pub(super) fn configure_decoder(&self, cmd: &mut Command) {
        if self.vp9_alpha() {
            tools::vp9_alpha_decoder(cmd);
        }
    }

    fn display(&self, op: &'static str) -> Result<(f64, u32, u32), MediaError> {
        let sar = self
            .sample_aspect_ratio
            .as_deref()
            .and_then(|s| s.split_once(':'))
            .and_then(|(a, b)| Some(a.parse::<f64>().ok()? / b.parse::<f64>().ok()?))
            .filter(|s| s.is_finite() && *s > 0.)
            .unwrap_or(1.);
        let rotation = self
            .side_data_list
            .iter()
            .find_map(|d| d.rotation)
            .unwrap_or(0.)
            .rem_euclid(360.);
        if self.width == 0 || self.height == 0 || !matches!(rotation, 0.0 | 90.0 | 180.0 | 270.0) {
            return Err(invalid(
                op,
                "invalid moving layer size or non-right-angle display rotation",
            ));
        }
        let aspect = f64::from(self.width) * sar / f64::from(self.height);
        Ok(if matches!(rotation, 90.0 | 270.0) {
            (1. / aspect, self.height, self.width)
        } else {
            (aspect, self.width, self.height)
        })
    }
}

/// A mask involving a movie is applied by FFmpeg before the combined transform.
fn deferred_mask<'a>(layer: &Layer<'a>) -> Option<Mask<'a>> {
    layer.mask.filter(|m| {
        matches!(layer.content, Content::Video { .. }) || matches!(m, Mask::Video { .. })
    })
}

/// Validate constraints independent of decoded geometry and frame counts.
pub(super) fn validate_structure(
    layers: &[Layer<'_>],
    first: Option<usize>,
    op: &'static str,
) -> Result<(), MediaError> {
    for (index, layer) in layers.iter().enumerate() {
        let indexed = |error: MediaError| {
            let error = error.at_input(crate::error::InputLocation::Layer(index));
            if let Some(first) = first {
                error.with_local_input_index(first + index)
            } else {
                error
            }
        };
        let error = |message| indexed(invalid(op, message));
        layer.validate().map_err(error)?;
        super::subtitles::validate_structure(layer, index).map_err(indexed)?;
        if let Some(range) = &layer.range
            && (range.is_empty() || layer.fade_in.max(layer.fade_out) > range.end - range.start)
        {
            return Err(error(
                "layer range or fades exceed the active output interval",
            ));
        }
        let mask = deferred_mask(layer);
        if (layer.motion.is_some() || mask.is_some()) && layer.blend.filter().is_some() {
            return Err(error("dynamic layer geometry requires normal blend"));
        }
        if (mask.is_some() || matches!(layer.content, Content::Video { .. }))
            && layer.transform.shear != (0., 0.)
        {
            return Err(error("moving video layers and masks do not support shear"));
        }
    }
    Ok(())
}

fn validate_layer(
    layer: &Layer<'_>,
    total: u32,
    canvas: (u32, u32),
    index: usize,
    op: &'static str,
) -> Result<Range<u32>, MediaError> {
    let range = layer.range.clone().unwrap_or(0..total);
    if range.is_empty()
        || range.end > total
        || layer.fade_in.max(layer.fade_out) > range.end - range.start
    {
        return Err(invalid(
            op,
            "layer range or fades exceed the active output interval",
        ));
    }
    let len = range.end - range.start;
    super::subtitles::validate_bounds(layer, canvas, len, index)?;
    if let Some(motion) = layer.motion {
        motion.validate(len)?;
    }
    Ok(range)
}

pub(super) async fn append(
    runner: &MediaProcessor,
    op: &'static str,
    (cmd, graph): (&mut Command, &mut String),
    staging: &Path,
    target: Target,
    layers: &[Layer<'_>],
) -> Result<String, MediaError> {
    let fps = target.fps;
    if layers.is_empty() {
        return Ok("picture".into());
    }
    // With no temporal inputs only the single staged still frame is needed.
    let total = u32::try_from(target.frames.unwrap_or(1))
        .map_err(|_| invalid(op, "composition frame count exceeds 32-bit range"))?;
    let mut picture = "picture".to_owned();
    let mut next_input = target.first_input;
    let (mut moving, mut blending) = (false, false);
    for (i, layer) in layers.iter().enumerate() {
        let input = target.first_input + target.omitted_inputs + i;
        let indexed = |e: MediaError| {
            e.with_local_input_index(input)
                .at_input(crate::error::InputLocation::Layer(i))
        };
        let range = validate_layer(layer, total, target.dimensions, i, op).map_err(indexed)?;
        let len = range.end - range.start;
        let repeat = !layer.needs_clock();
        let captions = matches!(layer.content, Content::Subtitles { .. });
        let fades = (layer.fade_in, layer.fade_out);
        let mode = layer.blend.filter();
        let motion = layer.motion;
        let mask = deferred_mask(layer);
        // Mask coordinates refer to the fitted box. Rotate or flip the combined
        // raster only once, after coverage has been applied.
        let (anchor, offset) = layer.anchor_offset();
        let transform = layer.transform;
        let mut scratch;
        let layer = if mask.is_some() {
            scratch = layer.clone();
            scratch.mask = None;
            scratch.transform = Default::default();
            &scratch
        } else {
            layer
        };
        let full = motion.is_some() || mask.is_some();
        let Some(mut prepared) =
            prepare_layer(runner, staging, &target, layer, (i, input), len, full)
                .await
                .map_err(indexed)?
        else {
            check_skipped_mask(runner, mask, input, fps, len)
                .await
                .map_err(indexed)?;
            continue;
        };

        if next_input == target.first_input {
            graph.push_str(&format!(
                ";[picture]format={},settb=1/{fps},setpts=N[composite]",
                if target.alpha { "gbrap" } else { "gbrp" }
            ));
            picture = "composite".into();
        }
        moving |= prepared.moving.is_some();
        prepared
            .open(cmd, fps, captions, if repeat { 1 } else { len })
            .map_err(indexed)?;
        let mut filters = prepared.filters;
        let rect = prepared.destination;
        let mut active = (rect.width, rect.height);
        let mut origin = prepared.origin;
        let source = next_input;
        next_input += 1;
        if let Some(mask) = mask {
            let result = append_mask(
                runner,
                (cmd, &mut filters),
                mask,
                staging,
                (i, next_input),
                (active, fps, len),
            )
            .await
            .map_err(|e| indexed(e.at_input(crate::error::InputLocation::Mask(i))))?;
            next_input += usize::from(result);
            if !transform.is_identity() {
                filters.push_str(",premultiply=inplace=1");
                active = transform_filters(&mut filters, transform, active, op).map_err(indexed)?;
                filters.push_str(",unpremultiply=inplace=1,format=gbrap");
                let (x, y) = anchor.position(target.dimensions, active);
                origin = (x + i64::from(offset.0), y + i64::from(offset.1));
            }
        }
        append_fades(&mut filters, len, fades);
        let position = if full {
            let motion = motion.unwrap_or_default();
            let pad = motion.filters(&mut filters, len, active).map_err(indexed)?;
            Some(motion.position(origin, range.start, len, pad))
        } else {
            None
        };
        graph.push_str(&format!(
            ";[{source}:V:0]{filters},settb=1/{fps},setpts=N+{}[layer{i}]",
            range.start
        ));
        blending |= mode.is_some();
        if let Some(position) = position {
            let policy = if repeat { "repeat" } else { "pass" };
            graph.push_str(&format!(";[{picture}][layer{i}]overlay={position}:format=gbrp:alpha=straight:eof_action={policy}[composite{i}]"))
        } else {
            append_layer(graph, &picture, i, rect, mode, repeat);
        }
        picture = format!("composite{i}");
    }
    if next_input != target.first_input {
        check_filters(runner, op, moving, blending).await?;
    }
    Ok(picture)
}

fn append_layer(
    graph: &mut String,
    picture: &str,
    i: usize,
    rect: Rect,
    mode: Option<&str>,
    repeat: bool,
) {
    let Rect {
        x,
        y,
        width,
        height,
    } = rect;
    let (base, layer) = if let Some(mode) = mode {
        // Framesync starts the patch when its first source frame arrives.
        graph.push_str(&format!(
            ";[{picture}]split[base{i}][region{i}];[region{i}]crop={width}:{height}:{x}:{y}:exact=1[back{i}];[layer{i}]split[pixels{i}][alpha{i}];[pixels{i}]format=gbrp[fg{i}];[alpha{i}]alphaextract[mask{i}];[back{i}][fg{i}]blend={mode}:shortest=1[mix{i}];[mix{i}][mask{i}]alphamerge=shortest=1[patch{i}]"
        ));
        (format!("base{i}"), format!("patch{i}"))
    } else {
        (picture.to_owned(), format!("layer{i}"))
    };
    let end = if repeat {
        "eof_action=repeat:repeatlast=1"
    } else {
        "eof_action=pass:repeatlast=0"
    };
    graph.push_str(&format!(
        ";[{base}][{layer}]overlay=x={x}:y={y}:eval=init:format=gbrp:alpha=straight:{end}[composite{i}]"
    ));
}

async fn check_filters(
    runner: &impl Runner,
    op: &'static str,
    moving: bool,
    blending: bool,
) -> Result<(), MediaError> {
    let mut needed = vec!["overlay", "fade", "tpad"];
    if moving {
        needed.extend(["premultiply", "unpremultiply", "rotate"]);
    }
    if blending {
        needed.extend(["blend", "alphamerge", "alphaextract"]);
    }
    tools::check_list(runner, op, Tool::Ffmpeg, "-filters", &needed).await
}

struct Prepared {
    moving: Option<Picture>,
    path: std::path::PathBuf,
    filters: String,
    destination: Rect,
    origin: (i64, i64),
}
impl Prepared {
    fn open(
        &mut self,
        cmd: &mut Command,
        fps: u32,
        captions: bool,
        hold: u32,
    ) -> Result<(), MediaError> {
        let demuxer = if let Some(pic) = &self.moving {
            pic.configure_decoder(cmd);
            tools::VIDEO
        } else {
            cmd.args(["-framerate", &fps.to_string()]);
            if captions {
                cmd.args(["-f", "image2", "-start_number", "0"]);
                "image2"
            } else {
                if hold > 1 {
                    self.filters
                        .push_str(&format!(",tpad=stop={}:stop_mode=clone", hold - 1));
                }
                "png_pipe"
            }
        };
        tools::input(cmd, demuxer, &self.path, super::render_video::OP)
    }
}

async fn prepare_layer(
    runner: &MediaProcessor,
    staging: &Path,
    target: &Target,
    layer: &Layer<'_>,
    (index, input): (usize, usize),
    active: u32,
    full: bool,
) -> Result<Option<Prepared>, MediaError> {
    let op = super::render_video::OP;
    let fps = target.fps;
    let invisible = layer.opacity == 0.
        || (active == 1 && (layer.fade_in > 0 || layer.fade_out > 0))
        || (active == 2 && layer.fade_in > 0 && layer.fade_out > 0);
    if matches!(layer.content, Content::Subtitles { .. }) {
        if invisible {
            super::subtitles::validate_invisible(layer, target.dimensions, index).await?;
            return Ok(None);
        }
        let (path, mut filters, size) =
            super::subtitles::stage(layer, staging, index, target.dimensions, active, fps).await?;
        let origin = layer.placement(target.dimensions, size);
        let Some((destination, (x, y))) = region(size, origin, target.dimensions, full) else {
            return Ok(None);
        };
        if size != (destination.width, destination.height) {
            filters.push_str(&format!(
                ",crop={}:{}:{x}:{y}:exact=1",
                destination.width, destination.height
            ));
        }
        return Ok(Some(Prepared {
            path,
            filters,
            origin,
            moving: None,
            destination,
        }));
    }
    let Content::Video {
        path,
        offset_frames,
    } = layer.content
    else {
        let still = layer::prepare(Some(runner), layer, target.dimensions, op, input).await?;
        let origin = (still.x, still.y);
        let Some((destination, (x, y))) =
            region(still.pixels.dimensions(), origin, target.dimensions, full)
        else {
            return Ok(None);
        };
        if invisible || !still.pixels.pixels().any(|p| p[3] > 0) {
            return Ok(None);
        }
        let path = stage(op, staging, still, index, input).await?;
        let Rect { width, height, .. } = destination;
        return Ok(Some(Prepared {
            moving: None,
            path,
            filters: format!("format=gbrap,crop={width}:{height}:{x}:{y}:exact=1"),
            destination,
            origin,
        }));
    };
    let need = offset_frames
        .checked_add(active)
        .ok_or_else(|| invalid(op, "moving layer source range overflows"))?;
    let cadence = format!("setpts=PTS-STARTPTS,fps={fps}");
    let p = picture(runner, op, path).await?;
    let count = count_filtered(runner, op, path, &cadence, Some(u64::from(need))).await?;
    if count < u64::from(need) {
        return Err(invalid(
            op,
            &format!(
                "layer source requires {need} normalized frames but only {count} are available"
            ),
        ));
    }
    let (geometry, raster) = moving_geometry(op, layer, p.display(op)?, target.dimensions)?;
    let origin = layer.placement(target.dimensions, raster);
    let Some((destination, (x, y))) = region(raster, origin, target.dimensions, full) else {
        return Ok(None);
    };
    if invisible {
        return Ok(None);
    }
    let opacity = layer.opacity;
    let Rect { width, height, .. } = destination;
    let filters = format!(
        "{cadence},trim=start_frame={offset_frames}:end_frame={need},setpts=PTS-STARTPTS,format=gbrap,premultiply=inplace=1,{geometry},crop={width}:{height}:{x}:{y}:exact=1,unpremultiply=inplace=1,colorchannelmixer=aa={opacity},format=gbrap"
    );
    Ok(Some(Prepared {
        moving: Some(p),
        path: path.into(),
        filters,
        destination,
        origin,
    }))
}

fn moving_geometry(
    op: &'static str,
    layer: &Layer<'_>,
    (aspect, sw, sh): (f64, u32, u32),
    canvas: (u32, u32),
) -> Result<(String, (u32, u32)), MediaError> {
    let ((w, h), mut filters) = match layer.resolved_fit(canvas) {
        Some(fit) => {
            let (w, h) = size(fit.canvas, false, op)?;
            let graph = match fit.framing {
                Framing::Contain => {
                    let (pw, ph) = still::contained(aspect, w, h);
                    format!("scale={pw}:{ph},pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:color=black@0")
                }
                Framing::Cover => {
                    let target = f64::from(w) / f64::from(h);
                    let cw = (f64::from(sw) * target / aspect)
                        .round()
                        .clamp(1., f64::from(sw)) as u32;
                    let ch = (f64::from(sh) * aspect / target)
                        .round()
                        .clamp(1., f64::from(sh)) as u32;
                    format!("crop={cw}:{ch}:(iw-ow)/2:(ih-oh)/2:exact=1,scale={w}:{h}")
                }
            };
            ((w, h), graph)
        }
        None => {
            let (w, h) = match layer.width() {
                Some(width) => {
                    let w = width
                        .resolve(canvas, 4096)
                        .ok_or_else(|| invalid(op, "invalid layer width"))?;
                    (w, (f64::from(w) / aspect).round().max(1.) as u32)
                }
                None => ((f64::from(sh) * aspect).round().max(1.) as u32, sh),
            };
            ((w, h), format!("scale={w}:{h}"))
        }
    };
    still_codec::buffer_limit(w, h, 16)
        .map_err(|e| still_codec::failure(op, Stage::Validation, None, e))?;
    filters.push_str(",setsar=1");
    let r = layer.radius;
    if r > w.min(h) / 2 {
        return Err(invalid(op, "corner radius exceeds half the shorter edge"));
    }
    if r > 0 {
        // All channels are premultiplied here. Apply the same coverage to RGB and alpha.
        let mask = format!(
            "clip({r}+0.5-hypot(max(0,{r}-min(X,W-1-X)-0.5),max(0,{r}-min(Y,H-1-Y)-0.5)),0,1)"
        );
        filters.push_str(&format!(",geq=r='r(X,Y)*{mask}':g='g(X,Y)*{mask}':b='b(X,Y)*{mask}':a='alpha(X,Y)*{mask}':interpolation=nearest"));
    }
    let raster = transform_filters(&mut filters, layer.transform, (w, h), op)?;
    Ok((filters, raster))
}

fn transform_filters(
    filters: &mut String,
    transform: super::layer_transform::Transform,
    (mut w, mut h): (u32, u32),
    op: &'static str,
) -> Result<(u32, u32), MediaError> {
    if transform.horizontal_flip {
        filters.push_str(",hflip");
    }
    if transform.vertical_flip {
        filters.push_str(",vflip");
    }
    match transform.rotation.rem_euclid(360.) {
        0. => {}
        90. => {
            filters.push_str(",transpose=clock");
            (w, h) = (h, w);
        }
        180. => {
            filters.push_str(",hflip,vflip");
        }
        270. => {
            filters.push_str(",transpose=cclock");
            (w, h) = (h, w);
        }
        angle => {
            let (s, c) = angle.to_radians().sin_cos();
            (w, h) = (
                (f64::from(w) * c.abs() + f64::from(h) * s.abs()).ceil() as u32,
                (f64::from(w) * s.abs() + f64::from(h) * c.abs()).ceil() as u32,
            );
            filters.push_str(&format!(
                ",rotate={}:ow={w}:oh={h}:fillcolor=black@0",
                angle.to_radians()
            ));
        }
    }
    still_codec::buffer_limit(w, h, 16)
        .map_err(|e| still_codec::failure(op, Stage::Validation, None, e))?;
    Ok((w, h))
}

fn append_fades(filters: &mut String, len: u32, (entry, exit): (u32, u32)) {
    if entry > 0 {
        filters.push_str(&format!(
            ",fade=in:s=0:n={}:alpha=1",
            entry.saturating_sub(1).max(1)
        ));
    }
    if exit > 0 {
        let frames = exit.saturating_sub(1).max(1);
        filters.push_str(&format!(
            ",fade=out:s={}:n={frames}:alpha=1",
            len - 1 - frames
        ));
    }
}

pub(super) struct Target {
    pub dimensions: (u32, u32),
    pub alpha: bool,
    pub first_input: usize,
    /// Primary inputs omitted after a playback cap. Diagnostics still use the request order.
    pub omitted_inputs: usize,
    pub fps: u32,
    pub frames: Option<u64>,
}
async fn stage(
    op: &'static str,
    staging: &Path,
    layer: layer::PreparedLayer,
    index: usize,
    input: usize,
) -> Result<std::path::PathBuf, MediaError> {
    let path = staging.with_file_name(format!("layer-{index}.png"));
    let file = path.clone();
    still_codec::blocking(op, Stage::Render, Some(input), move || {
        layer.pixels.save_with_format(file, image::ImageFormat::Png)
    })
    .await?;
    Ok(path)
}

/// Intersects the layer with the canvas and returns coordinates in both rasters.
fn region(
    (w, h): (u32, u32),
    (x, y): (i64, i64),
    canvas: (u32, u32),
    full: bool,
) -> Option<(Rect, (i64, i64))> {
    if full {
        Some((Rect::new(0, 0, w, h), (0, 0)))
    } else {
        visible_region((w, h), (x, y), canvas)
    }
}
fn visible_region(
    (w, h): (u32, u32),
    (x, y): (i64, i64),
    (cw, ch): (u32, u32),
) -> Option<(Rect, (i64, i64))> {
    let (u, v) = (x.max(0), y.max(0));
    let w = (x + i64::from(w)).min(i64::from(cw)) - u;
    let h = (y + i64::from(h)).min(i64::from(ch)) - v;
    if w <= 0 || h <= 0 {
        return None;
    }
    Some((
        Rect::new(u as u32, v as u32, w as u32, h as u32),
        (u - x, v - y),
    ))
}

/// Skipping invisible pixels must not turn an invalid source into a valid request.
async fn check_skipped_mask(
    r: &impl Runner,
    mask: Option<Mask<'_>>,
    input: usize,
    fps: u32,
    len: u32,
) -> Result<(), MediaError> {
    match mask {
        Some(Mask::Video {
            path,
            offset_frames,
            channel,
        }) => {
            check_video_mask(r, path, channel, offset_frames, fps, len).await?;
        }
        Some(Mask::Image {
            input: source,
            channel,
        }) => {
            still_codec::mask(
                super::render_video::OP,
                input,
                source,
                channel == MaskChannel::Alpha,
            )
            .await?;
        }
        _ => {}
    }
    Ok(())
}

async fn check_video_mask(
    r: &impl Runner,
    path: &Path,
    channel: MaskChannel,
    offset_frames: u32,
    fps: u32,
    len: u32,
) -> Result<(Picture, u64, String), MediaError> {
    let op = "render_video";
    let need = u64::from(offset_frames) + u64::from(len);
    let cadence = format!("setpts=PTS-STARTPTS,fps={fps}");
    let pic = picture(r, op, path).await?;
    if channel == MaskChannel::Alpha
        && !pic.vp9_alpha()
        && !pic.pix_fmt.as_deref().is_some_and(|x| {
            x.starts_with("yuva")
                || x.starts_with("gbrap")
                || matches!(x, "rgba" | "bgra" | "argb" | "abgr")
        })
    {
        return Err(invalid(op, "moving mask lacks decoded alpha"));
    }
    if count_filtered(r, op, path, &cadence, Some(need)).await? < need {
        return Err(invalid(op, "mask ends before layer"));
    }
    Ok((pic, need, cadence))
}

/// Combine fitted coverage with the original alpha, never replacing it.
async fn append_mask(
    r: &MediaProcessor,
    (cmd, s): (&mut Command, &mut String),
    mask: Mask<'_>,
    staging: &Path,
    (i, input): (usize, usize),
    ((w, h), fps, len): ((u32, u32), u32, u32),
) -> Result<bool, MediaError> {
    let op = "render_video";
    let channel = match mask {
        Mask::ChromaKey {
            color: [red, green, blue],
            similarity,
            softness,
        } => {
            let d = format!(
                "sqrt(pow(r(X,Y)-{red},2)+pow(g(X,Y)-{green},2)+pow(b(X,Y)-{blue},2))/441.67294"
            );
            let k = if softness == 0. {
                format!("gt({d},{similarity})")
            } else {
                format!("clip(({d}-{similarity})/{softness},0,1)")
            };
            s.push_str(&format!(
                ",geq=r='r(X,Y)':g='g(X,Y)':b='b(X,Y)':a='alpha(X,Y)*{k}':interpolation=nearest"
            ));
            return Ok(false);
        }
        Mask::Video {
            path,
            offset_frames,
            channel,
        } => {
            let (pic, need, cadence) =
                check_video_mask(r, path, channel, offset_frames, fps, len).await?;
            pic.configure_decoder(cmd);
            tools::input(cmd, tools::VIDEO, path, op)?;
            format!(
                "{cadence},trim=start_frame={offset_frames}:end_frame={need},setpts=PTS-STARTPTS,scale={w}:{h},format=gbrap,{}",
                match channel {
                    MaskChannel::Alpha => "alphaextract",
                    MaskChannel::Luminance =>
                        "geq=r='r(X,Y)':g='g(X,Y)':b='b(X,Y)':a='0.2126*r(X,Y)+0.7152*g(X,Y)+0.0722*b(X,Y)':interpolation=nearest,alphaextract",
                }
            )
        }
        Mask::Image { .. } => {
            let data = super::mask::apply(
                image::RgbaImage::from_pixel(w, h, image::Rgba([255; 4])),
                mask,
                op,
                i,
            )
            .await?;
            let path = stage(
                op,
                staging,
                layer::PreparedLayer {
                    pixels: data,
                    x: 0,
                    y: 0,
                },
                i + 1000000,
                input,
            )
            .await?;
            cmd.arg("-framerate").arg(fps.to_string());
            tools::input(cmd, "png_pipe", &path, op)?;
            "format=gbrap,alphaextract".into()
        }
    };
    s.push_str(&format!(",split[maskfg{i}][original{i}];[original{i}]alphaextract[originala{i}];[{input}:V:0]{channel}[matte{i}];[originala{i}][matte{i}]blend=all_mode=multiply[coverage{i}];[maskfg{i}][coverage{i}]alphamerge,format=gbrap"));
    Ok(true)
}
pub(super) async fn display_size(
    r: &impl Runner,
    path: &Path,
    op: &'static str,
) -> Result<(u32, u32), MediaError> {
    let (_, w, h) = picture(r, op, path).await?.display(op)?;
    Ok((w, h))
}

#[cfg(test)]
#[path = "tests/video_composition.rs"]
mod tests;
