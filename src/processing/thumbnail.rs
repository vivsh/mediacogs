//! Bounded still-image and video thumbnails with verified file or buffer output.
#[cfg(feature = "ffmpeg")]
use super::{ImageEncoding, ImageOutput, image::size};
use super::{Stage, still, still_codec};
#[cfg(feature = "ffmpeg")]
use crate::Canvas;
use crate::MediaError;
use image::RgbaImage;

#[cfg(feature = "ffmpeg")]
pub(super) fn validate(
    op: &'static str,
    w: u32,
    h: u32,
    encoding: ImageEncoding,
) -> Result<(u32, u32), MediaError> {
    still::validate_encoding(op, encoding)?;
    size(Canvas::new(w, h), false, op)
}

/// Limit both axes to their source size and share native resampling, encoding and publication.
#[cfg(feature = "ffmpeg")]
pub(super) async fn thumbnail(
    op: &'static str,
    pixels: RgbaImage,
    sar: f64,
    (w, h): (u32, u32),
    encoding: ImageEncoding,
    output: ImageOutput<'_>,
) -> Result<(), MediaError> {
    let (pixels, dimensions) = resize(op, pixels, sar, (w, h)).await?;
    still::publish(op, output, encoding, pixels, dimensions).await
}

/// Size a raster within the bounds without padding or upscaling.
pub(super) async fn resize(
    op: &'static str,
    pixels: RgbaImage,
    sar: f64,
    (w, h): (u32, u32),
) -> Result<(RgbaImage, (u32, u32)), MediaError> {
    let (sw, sh) = pixels.dimensions();
    let (w, h) = still::contained(f64::from(sw) * sar / f64::from(sh), w.min(sw), h.min(sh));
    let pixels =
        still_codec::blocking(op, Stage::Render, None, move || still::resize(pixels, w, h)).await?;
    Ok((pixels, (w, h)))
}
