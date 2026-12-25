//! Streaming RGB composition on the existing output picture clock.
use super::{
    Framing, Layer, LocalIssue, LocalMediaDiagnostic, LocalStage, MediaProcessor, Rect, Tool,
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
struct Picture {
    width: u32,
    height: u32,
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

async fn picture(
    runner: &impl Runner,
    op: &'static str,
    path: &Path,
) -> Result<Picture, MediaError> {
    let mut cmd = tools::command(Tool::Ffprobe);
    cmd.args([
        "-select_streams",
        "V:0",
        "-show_entries",
        "stream=width,height,sample_aspect_ratio,color_transfer:stream_side_data=rotation",
        "-of",
        "json",
    ]);
    tools::input(&mut cmd, tools::VIDEO, path, op)?;
    let report = runner
        .run(op, LocalStage::Probe, Tool::Ffprobe, cmd, 16384)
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

pub(super) async fn append(
    runner: &MediaProcessor,
    op: &'static str,
    (cmd, graph): (&mut Command, &mut String),
    staging: &Path,
    target: Target,
    layers: Vec<Layer<'_>>,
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
    for (i, layer) in layers.into_iter().enumerate() {
        let input = target.first_input + target.omitted_inputs + i;
        layer
            .validate()
            .map_err(|m| invalid(op, m).with_local_input_index(input))?;
        let repeat = !layer.needs_clock();
        let range = layer.range.clone().unwrap_or(0..total);
        let fades = (layer.fade_in, layer.fade_out);
        if range.is_empty()
            || range.end > total
            || fades.0 > range.end - range.start
            || fades.1 > range.end - range.start
        {
            return Err(
                invalid(op, "layer range or fades exceed the active output interval")
                    .with_local_input_index(input),
            );
        }
        let mode = layer.blend.filter();
        let Some(prepared) = prepare_layer(
            runner,
            op,
            staging,
            &target,
            LayerInput {
                layer,
                index: i,
                input,
                fps,
                range: &range,
            },
        )
        .await
        .map_err(|e| e.with_local_input_index(input))?
        else {
            continue;
        };

        if next_input == target.first_input {
            graph.push_str(&format!(
                ";[picture]format=gbrp,settb=1/{fps},setpts=N[composite]"
            ));
            picture = "composite".into();
        }
        let mut filters = prepared.filters;
        if prepared.moving {
            moving = true;
        } else {
            cmd.args(["-framerate", &fps.to_string()]);
            if !repeat && range.len() > 1 {
                filters.push_str(&format!(",tpad=stop={}:stop_mode=clone", range.len() - 1));
            }
        }
        let demuxer = if prepared.moving {
            tools::VIDEO
        } else {
            "png_pipe"
        };
        tools::input(cmd, demuxer, &prepared.path, op)
            .map_err(|e| e.with_local_input_index(input))?;
        append_fades(&mut filters, range.end - range.start, fades);
        graph.push_str(&format!(
            ";[{next_input}:V:0]{filters},settb=1/{fps},setpts=N+{}[layer{i}]",
            range.start
        ));
        next_input += 1;
        blending |= mode.is_some();
        append_layer(graph, &picture, i, prepared.destination, mode, repeat);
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
    let mut cmd = tools::command(Tool::Ffmpeg);
    cmd.arg("-filters");
    let list = runner
        .run(op, LocalStage::Discovery, Tool::Ffmpeg, cmd, 128 * 1024)
        .await?;
    let list =
        std::str::from_utf8(&list).map_err(|_| invalid(op, "invalid FFmpeg filter listing"))?;
    let needed = ["overlay", "fade", "tpad"]
        .into_iter()
        .chain(
            moving
                .then_some(["premultiply", "unpremultiply", "rotate"])
                .into_iter()
                .flatten(),
        )
        .chain(
            blending
                .then_some(["blend", "alphamerge", "alphaextract"])
                .into_iter()
                .flatten(),
        );
    for filter in needed {
        if !list
            .lines()
            .any(|line| line.split_whitespace().nth(1) == Some(filter))
        {
            return Err(LocalMediaDiagnostic::new(
                LocalStage::Discovery,
                LocalIssue::IncompatibleBuild,
            )
            .error(op, format!("composition requires FFmpeg filter {filter}")));
        }
    }
    Ok(())
}

struct Prepared {
    moving: bool,
    path: std::path::PathBuf,
    filters: String,
    destination: Rect,
}
struct LayerInput<'a> {
    layer: Layer<'a>,
    index: usize,
    input: usize,
    fps: u32,
    range: &'a Range<u32>,
}

async fn prepare_layer(
    runner: &MediaProcessor,
    op: &'static str,
    staging: &Path,
    target: &Target,
    layer: LayerInput<'_>,
) -> Result<Option<Prepared>, MediaError> {
    let LayerInput {
        layer,
        index,
        input,
        fps,
        range,
    } = layer;
    let active = range.end - range.start;
    let invisible = active == 0
        || layer.opacity == 0.
        || (active == 1 && (layer.fade_in > 0 || layer.fade_out > 0))
        || (active == 2 && layer.fade_in > 0 && layer.fade_out > 0);
    let offset_frames = layer.offset_frames;
    let Content::Video { path } = layer.content else {
        let still = layer::prepare(Some(runner), layer, target.dimensions, op, input).await?;
        let Some((destination, (x, y))) = visible_region(
            still.pixels.dimensions(),
            (still.x, still.y),
            target.dimensions,
        ) else {
            return Ok(None);
        };
        if invisible || !still.pixels.pixels().any(|p| p[3] > 0) {
            return Ok(None);
        }
        let path = stage(op, staging, still, index, input).await?;
        let Rect { width, height, .. } = destination;
        return Ok(Some(Prepared {
            moving: false,
            path,
            filters: format!("format=gbrap,crop={width}:{height}:{x}:{y}:exact=1"),
            destination,
        }));
    };
    if layer.transform.shear != (0., 0.) {
        return Err(invalid(op, "moving video layers do not support shear"));
    }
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
    let (geometry, raster) = moving_geometry(op, &layer, p.display(op)?, target.dimensions)?;
    let Some((destination, (x, y))) = visible_region(
        raster,
        layer.placement(target.dimensions, raster),
        target.dimensions,
    ) else {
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
        moving: true,
        path: path.into(),
        filters,
        destination,
    }))
}

fn moving_geometry(
    op: &'static str,
    layer: &Layer<'_>,
    (aspect, sw, sh): (f64, u32, u32),
    canvas: (u32, u32),
) -> Result<(String, (u32, u32)), MediaError> {
    let ((mut w, mut h), mut filters) = match layer.resolved_fit(canvas) {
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
            let (w, h) = match layer.width {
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
        .map_err(|e| still_codec::failure(op, LocalStage::Validation, None, e))?;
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
    if layer.transform.horizontal_flip {
        filters.push_str(",hflip");
    }
    if layer.transform.vertical_flip {
        filters.push_str(",vflip");
    }
    match layer.transform.rotation.rem_euclid(360.) {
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
        .map_err(|e| still_codec::failure(op, LocalStage::Validation, None, e))?;
    Ok((filters, (w, h)))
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
    still_codec::blocking(op, LocalStage::Render, Some(input), move || {
        layer.pixels.save_with_format(file, image::ImageFormat::Png)
    })
    .await?;
    Ok(path)
}

/// Intersects the layer with the canvas and returns coordinates in both rasters.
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
