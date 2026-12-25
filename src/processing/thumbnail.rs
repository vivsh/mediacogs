//! Bounded still-image and video thumbnails with verified file or buffer output.
use super::{
    ExecuteLocal, ImageEncoding, ImageInput, ImageOutput, ImageProcessor, LocalRequest, LocalStage,
    client::private, image::size, still, still_codec,
};
use crate::{Canvas, MediaError};
use image::RgbaImage;

/// Fits the full encoded still inside the given bounds without padding or upscaling.
#[derive(Debug)]
#[non_exhaustive]
pub struct ImageThumbnail<'a> {
    /// PNG, JPEG or WebP file or encoded bytes.
    pub input: ImageInput<'a>,
    /// New file or buffer to replace after verification.
    pub output: ImageOutput<'a>,
    /// Maximum output width, from 1 through 4096.
    pub max_width: u32,
    /// Maximum output height, from 1 through 4096.
    pub max_height: u32,
    /// Output codec, independent of the destination filename.
    pub encoding: ImageEncoding,
}
impl<'a> ImageThumbnail<'a> {
    /// Builds a PNG thumbnail request. Bounds and source content are checked during execution.
    pub fn new(
        input: impl Into<ImageInput<'a>>,
        output: impl Into<ImageOutput<'a>>,
        max_width: u32,
        max_height: u32,
    ) -> Self {
        Self {
            input: input.into(),
            output: output.into(),
            max_width,
            max_height,
            encoding: ImageEncoding::Png,
        }
    }
    /// Selects PNG, JPEG with a quality setting, or lossless WebP.
    pub fn with_encoding(mut self, encoding: ImageEncoding) -> Self {
        self.encoding = encoding;
        self
    }
}
impl private::Sealed for ImageThumbnail<'_> {}
impl LocalRequest for ImageThumbnail<'_> {
    type Output = ();
}
impl ExecuteLocal<ImageThumbnail<'_>> for ImageProcessor {
    async fn execute(&self, req: ImageThumbnail<'_>) -> Result<(), MediaError> {
        const OP: &str = "image_thumbnail";
        let bounds = validate(OP, req.max_width, req.max_height, req.encoding)?;
        let (pixels, _) =
            still_codec::decode(OP, LocalStage::Validation, 0, req.input, None).await?;
        thumbnail(OP, pixels, 1., bounds, req.encoding, req.output).await
    }
}

pub(super) fn validate(
    op: &'static str,
    w: u32,
    h: u32,
    encoding: ImageEncoding,
) -> Result<(u32, u32), MediaError> {
    still::validate_encoding(op, encoding)?;
    size(Canvas::exact(w, h), false, op)
}

/// Limit both axes to their source size and share native resampling, encoding and publication.
pub(super) async fn thumbnail(
    op: &'static str,
    pixels: RgbaImage,
    sar: f64,
    (w, h): (u32, u32),
    encoding: ImageEncoding,
    output: ImageOutput<'_>,
) -> Result<(), MediaError> {
    let (sw, sh) = pixels.dimensions();
    let (w, h) = still::contained(f64::from(sw) * sar / f64::from(sh), w.min(sw), h.min(sh));
    let pixels = still_codec::blocking(op, LocalStage::Render, None, move || {
        still::resize(pixels, w, h)
    })
    .await?;
    still::publish(op, output, encoding, pixels, (w, h)).await
}
