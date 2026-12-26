//! Standalone still geometry and PNG rendering. All pixel buffers belong to one execution.
#[cfg(feature = "ffmpeg")]
use super::MediaProcessor;
use super::{
    Fit, Framing, ImageBase, ImageEncoding, ImageInput, ImageOutput, Layer, Rect,
    diagnostic::*,
    image::{invalid, still_size},
    layer, publish as tools, still_codec as codec,
};
use crate::MediaError;
use image::{ImageEncoder, ImageResult, Rgba, RgbaImage, imageops};
use std::{
    fs::File,
    io::{BufWriter, Cursor, Write},
};

/// Check crop edges using subtraction so extreme caller-supplied coordinates cannot wrap.
pub(crate) fn checked_crop(
    op: &'static str,
    crop: &Rect,
    (w, h): (u32, u32),
) -> Result<(), MediaError> {
    if crop.width == 0
        || crop.height == 0
        || crop.width > w
        || crop.height > h
        || crop.x > w - crop.width
        || crop.y > h - crop.height
    {
        return Err(invalid(op, "crop must fit inside the original raster"));
    }
    Ok(())
}

/// Fit a display aspect into two positive bounds, rounding to the nearest pixel.
pub(crate) fn contained(aspect: f64, w: u32, h: u32) -> (u32, u32) {
    let width = (f64::from(h) * aspect).round().clamp(1., f64::from(w));
    let height = (f64::from(w) / aspect).round().clamp(1., f64::from(h));
    (width as u32, height as u32)
}

/// Resample in premultiplied alpha so invisible RGB cannot bleed into visible edges.
pub(crate) fn resize(src: RgbaImage, w: u32, h: u32) -> ImageResult<RgbaImage> {
    resize_with_filter(src, w, h, imageops::FilterType::CatmullRom)
}

pub(crate) fn resize_with_filter(
    src: RgbaImage,
    w: u32,
    h: u32,
    filter: imageops::FilterType,
) -> ImageResult<RgbaImage> {
    if src.dimensions() == (w, h) {
        return Ok(src);
    }
    codec::buffer_limit(w, h, 4)?;
    codec::buffer_limit(src.width(), h, 16)?;
    if src.pixels().all(|p| p[3] == 255) {
        return Ok(imageops::resize(&src, w, h, filter));
    }
    codec::buffer_limit(src.width(), src.height(), 16)?;
    codec::buffer_limit(w, h, 16)?;
    let premultiplied = image::Rgba32FImage::from_fn(src.width(), src.height(), |x, y| {
        let p = src.get_pixel(x, y);
        let a = f32::from(p[3]) / 255.;
        Rgba([
            f32::from(p[0]) / 255. * a,
            f32::from(p[1]) / 255. * a,
            f32::from(p[2]) / 255. * a,
            a,
        ])
    });
    let scaled = imageops::resize(&premultiplied, w, h, filter);
    Ok(RgbaImage::from_fn(w, h, |x, y| {
        let p = scaled.get_pixel(x, y);
        let a = (p[3] * 255.).round() as u8;
        if a == 0 {
            return Rgba([0; 4]);
        }
        let channel = |n: f32| (n / p[3] * 255.).round() as u8;
        Rgba([channel(p[0]), channel(p[1]), channel(p[2]), a])
    }))
}

/// Center the entire source in transparent padding, or center-crop before scaling to fill.
pub(super) fn fit(src: RgbaImage, w: u32, h: u32, framing: Framing) -> ImageResult<RgbaImage> {
    let (sw, sh) = src.dimensions();
    match framing {
        Framing::Contain => {
            let (pw, ph) = contained(f64::from(sw) / f64::from(sh), w, h);
            let picture = resize(src, pw, ph)?;
            if (pw, ph) == (w, h) {
                return Ok(picture);
            }
            let mut canvas = RgbaImage::new(w, h);
            imageops::replace(
                &mut canvas,
                &picture,
                i64::from((w - pw) / 2),
                i64::from((h - ph) / 2),
            );
            Ok(canvas)
        }
        Framing::Cover => {
            let aspect = f64::from(w) / f64::from(h);
            let cw = (f64::from(sh) * aspect)
                .clamp(1., f64::from(sw))
                .round_ties_even() as u32;
            let ch = (f64::from(sw) / aspect)
                .clamp(1., f64::from(sh))
                .round_ties_even() as u32;
            let cropped = if (cw, ch) == (sw, sh) {
                src
            } else {
                let center = |space| (f64::from(space) / 2.).round_ties_even() as u32;
                imageops::crop_imm(&src, center(sw - cw), center(sh - ch), cw, ch).to_image()
            };
            resize(cropped, w, h)
        }
    }
}

pub(super) fn validate_encoding(
    op: &'static str,
    encoding: ImageEncoding,
) -> Result<(), MediaError> {
    if let ImageEncoding::Jpeg { quality } = encoding
        && !(1..=100).contains(&quality)
    {
        return Err(invalid(op, "JPEG quality must be from 1 through 100"));
    }
    Ok(())
}

/// Decodes the original raster, using the media processor's SOF3 fallback when available.
pub(super) async fn decode_source(
    #[cfg(feature = "ffmpeg")] processor: Option<&MediaProcessor>,
    input: ImageInput<'_>,
    index: usize,
    op: &'static str,
) -> Result<RgbaImage, MediaError> {
    decode_with_aspect(
        #[cfg(feature = "ffmpeg")]
        processor,
        input,
        index,
        op,
    )
    .await
    .map(|(pixels, _)| pixels)
}

/// Decode straight-alpha pixels and the source pixel aspect ratio.
pub(super) async fn decode_with_aspect(
    #[cfg(feature = "ffmpeg")] processor: Option<&MediaProcessor>,
    input: ImageInput<'_>,
    index: usize,
    op: &'static str,
) -> Result<(RgbaImage, f64), MediaError> {
    #[cfg(feature = "ffmpeg")]
    if let Some(processor) = processor
        && let Some(decoded) = super::lossless_jpeg::normalize(processor, input, index, op).await?
    {
        return Ok(decoded);
    }
    codec::decode(op, Stage::Validation, index, input, None).await
}

/// Composite borrowed layers into one raster without encoding an intermediate image.
pub(super) async fn raster(
    #[cfg(feature = "ffmpeg")] processor: Option<&MediaProcessor>,
    base: ImageBase<'_>,
    crop: Option<Rect>,
    target: Option<Fit>,
    layers: &[Layer<'_>],
    op: &'static str,
) -> Result<(RgbaImage, (u32, u32)), MediaError> {
    for (index, layer) in layers.iter().enumerate() {
        validate_layer(op, layer, index + 1)
            .map_err(|e| e.at_input(InputLocation::Layer(index)))?;
    }
    if let Some(fit) = target {
        still_size(fit.canvas, op)?;
    }
    if crop.is_some_and(|r| r.width == 0 || r.height == 0) {
        return Err(invalid(op, "crop dimensions must be positive"));
    }
    let src = match base {
        ImageBase::Source(input) => decode_source(
            #[cfg(feature = "ffmpeg")]
            processor,
            input,
            0,
            op,
        )
        .await
        .map_err(|e| e.at_input(InputLocation::Base))?,
        ImageBase::Blank(canvas) => {
            let (w, h) = still_size(canvas, op)?;
            codec::blocking(op, Stage::Render, None, move || Ok(RgbaImage::new(w, h))).await?
        }
    };
    let mut expected = src.dimensions();
    if let Some(c) = &crop {
        checked_crop(op, c, expected)?;
        expected = (c.width, c.height);
    }
    if let Some(Fit { canvas, .. }) = target {
        expected = (canvas.width, canvas.height);
    }
    let (w, h) = expected;
    let mut picture = codec::blocking(op, Stage::Render, None, move || {
        let mut picture = match crop {
            Some(c) => imageops::crop_imm(&src, c.x, c.y, c.width, c.height).to_image(),
            None => src,
        };
        if let Some(f) = target {
            picture = fit(picture, w, h, f.framing)?;
        }
        Ok(picture)
    })
    .await?;
    for (index, layer) in layers.iter().enumerate() {
        let input_index = index + 1;
        let mode = layer.blend;
        let layer = layer::prepare(
            #[cfg(feature = "ffmpeg")]
            processor,
            layer,
            expected,
            op,
            input_index,
        )
        .await
        .map_err(|e| e.at_input(InputLocation::Layer(index)))?;
        picture = codec::blocking(op, Stage::Render, Some(input_index), move || {
            super::blend::composite(mode, &mut picture, &layer.pixels, layer.x, layer.y);
            Ok(picture)
        })
        .await?;
    }
    Ok((picture, expected))
}

/// Reject video-only layer controls and malformed still options before opening the source.
fn validate_layer(
    op: &'static str,
    layer: &Layer<'_>,
    input_index: usize,
) -> Result<(), MediaError> {
    #[cfg(feature = "ffmpeg")]
    if layer.motion.is_some() {
        return Err(invalid(op, "motion requires video output").with_local_input_index(input_index));
    }
    #[cfg(feature = "ffmpeg")]
    if layer.range.is_some() || layer.fade_in != 0 || layer.fade_out != 0 {
        return Err(invalid(op, "layer ranges and fades require a video output")
            .with_local_input_index(input_index));
    }
    layer
        .validate()
        .map_err(|reason| invalid(op, reason).with_local_input_index(input_index))?;
    #[cfg(feature = "ffmpeg")]
    if matches!(layer.content, layer::Content::Video { .. }) {
        return Err(
            invalid(op, "moving layers require a video output").with_local_input_index(input_index)
        );
    }
    #[cfg(feature = "ffmpeg")]
    if matches!(layer.content, layer::Content::Subtitles { .. }) {
        return Err(
            invalid(op, "subtitle tracks require video output").with_local_input_index(input_index)
        );
    }
    #[cfg(feature = "ffmpeg")]
    if matches!(layer.mask, Some(super::Mask::Video { .. })) {
        return Err(invalid(op, "video masks require a moving timeline")
            .with_local_input_index(input_index));
    }
    Ok(())
}

/// Encode the finished pixels, flattening transparency onto white for JPEG.
fn encode(
    writer: impl Write,
    pixels: RgbaImage,
    encoding: ImageEncoding,
) -> ImageResult<image::ImageFormat> {
    let (w, h) = pixels.dimensions();
    match encoding {
        ImageEncoding::Png => {
            image::codecs::png::PngEncoder::new(writer).write_image(
                pixels.as_raw(),
                w,
                h,
                image::ExtendedColorType::Rgba8,
            )?;
            Ok(image::ImageFormat::Png)
        }
        ImageEncoding::WebP => {
            image::codecs::webp::WebPEncoder::new_lossless(writer).write_image(
                pixels.as_raw(),
                w,
                h,
                image::ExtendedColorType::Rgba8,
            )?;
            Ok(image::ImageFormat::WebP)
        }
        ImageEncoding::Jpeg { quality } => {
            let rgb = image::RgbImage::from_fn(w, h, |x, y| {
                let p = pixels.get_pixel(x, y);
                let alpha = u32::from(p[3]);
                let flatten =
                    |v: u8| ((u32::from(v) * alpha + 255 * (255 - alpha) + 127) / 255) as u8;
                image::Rgb([flatten(p[0]), flatten(p[1]), flatten(p[2])])
            });
            image::codecs::jpeg::JpegEncoder::new_with_quality(writer, quality).write_image(
                rgb.as_raw(),
                w,
                h,
                image::ExtendedColorType::Rgb8,
            )?;
            Ok(image::ImageFormat::Jpeg)
        }
    }
}

/// Verify the actual staged bytes before the hard link or the caller's vector replacement.
pub(super) async fn publish(
    op: &'static str,
    output: ImageOutput<'_>,
    encoding: ImageEncoding,
    picture: RgbaImage,
    expected: (u32, u32),
) -> Result<(), MediaError> {
    match output {
        ImageOutput::File(path) => {
            tools::render(op, path, async move |staged| {
                let target = staged.to_owned();
                let format = codec::blocking(op, Stage::Render, None, move || {
                    let mut writer = BufWriter::new(File::create_new(target)?);
                    let format = encode(&mut writer, picture, encoding)?;
                    writer.flush()?;
                    Ok(format)
                })
                .await?;
                codec::verify_file(op, staged, format, expected).await
            })
            .await
        }
        ImageOutput::Buffer(target) => {
            *target = encode_bytes(op, encoding, picture, expected).await?;
            Ok(())
        }
    }
}

/// Encode and verify one owned byte vector before handing it to the caller.
pub(super) async fn encode_bytes(
    op: &'static str,
    encoding: ImageEncoding,
    picture: RgbaImage,
    expected: (u32, u32),
) -> Result<Vec<u8>, MediaError> {
    let (bytes, format) = codec::blocking(op, Stage::Render, None, move || {
        let mut bytes = Vec::new();
        let format = encode(&mut bytes, picture, encoding)?;
        Ok((bytes, format))
    })
    .await?;
    tokio::task::spawn_blocking(move || {
        codec::verify(op, Cursor::new(&bytes), format, expected)?;
        Ok(bytes)
    })
    .await
    .map_err(|e| io_error(op, Stage::Verification, std::io::Error::other(e)))?
}
