use super::{
    Framing, ImageInput, LocalStage, MediaProcessor, Rect,
    image::{invalid, size},
    render_video::OP,
    still, still_codec, video,
};
use crate::{Canvas, MediaError};
use std::path::{Path, PathBuf};
/// Builds the camera filter from in-bounds rectangles and the exact requested output geometry.
pub(super) fn camera(
    crops: Option<&(Rect, Rect)>,
    source: (u32, u32),
    canvas: Canvas,
    frames: u32,
    framing: Framing,
    alpha: bool,
) -> Result<String, MediaError> {
    let Some((start, end)) = crops else {
        return video::fit(canvas, framing, alpha, OP);
    };
    let (w, h) = size(canvas, true, OP)?;
    for crop in [start, end] {
        still::checked_crop(OP, crop, source)?;
        if u64::from(crop.width) * u64::from(h) != u64::from(crop.height) * u64::from(w) {
            return Err(invalid(
                OP,
                "pan/zoom crops must match the output canvas aspect",
            ));
        }
    }
    if start == end {
        return Ok(format!(
            "crop={}:{}:{}:{}:exact=1,scale={w}:{h}:flags=bicubic,setsar=1",
            start.width, start.height, start.x, start.y
        ));
    }
    if frames == 1 {
        return Err(invalid(
            OP,
            "distinct pan/zoom endpoints require at least two frames",
        ));
    }
    // The perspective filter counts its first output frame as 1.
    let last = frames - 1;
    let lerp = |a: u32, b: u32| format!("{a}+({b}-{a})*(on-1)/{last}");
    let left = lerp(start.x, end.x);
    let top = lerp(start.y, end.y);
    let right = lerp(start.x + start.width, end.x + end.width);
    let bottom = lerp(start.y + start.height, end.y + end.height);
    // Map the interpolated source corners to a full raster, then scale to the output canvas.
    Ok(format!(
        "perspective=sense=source:eval=frame:interpolation=cubic:x0='{left}':y0='{top}':x1='{right}':y1='{top}':x2='{left}':y2='{bottom}':x3='{right}':y3='{bottom}',scale={w}:{h}:flags=bicubic,setsar=1"
    ))
}

/// Stage one source image, releasing its raster before decoding the next clip.
pub(super) async fn stage(
    r: &MediaProcessor,
    input: ImageInput<'_>,
    index: usize,
    output: &Path,
    crops: Option<&(Rect, Rect)>,
    frames: u32,
    target: (Option<Canvas>, Framing, bool),
) -> Result<(PathBuf, Canvas, String), MediaError> {
    let pixels = still::decode_source(Some(r), input, index, OP).await?;
    let (w, h) = pixels.dimensions();
    let canvas = target.0.unwrap_or_else(|| {
        crops.map_or(Canvas::exact(w, h), |(start, _)| {
            Canvas::exact(start.width, start.height)
        })
    });
    let camera = camera(crops, (w, h), canvas, frames, target.1, target.2)?;
    let source = output.with_file_name(format!("still-{index}.png"));
    let file = source.clone();
    still_codec::blocking(OP, LocalStage::Render, Some(index), move || {
        if target.2 {
            return pixels.save_with_format(file, image::ImageFormat::Png);
        }
        // MP4 picture is opaque. Composite the still against black before sampling.
        let opaque = image::RgbImage::from_fn(w, h, |x, y| {
            let p = pixels[(x, y)];
            let channel = |value: u8| ((u32::from(value) * u32::from(p[3]) + 127) / 255) as u8;
            image::Rgb([channel(p[0]), channel(p[1]), channel(p[2])])
        });
        opaque.save_with_format(file, image::ImageFormat::Png)
    })
    .await?;
    Ok((
        source,
        canvas,
        format!(
            "format={},tpad=stop={}:stop_mode=clone,{}",
            if target.2 { "gbrap" } else { "yuv444p" },
            frames - 1,
            camera
        ),
    ))
}
