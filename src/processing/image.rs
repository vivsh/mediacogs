#[cfg(feature = "ffmpeg")]
use super::{ExecuteLocal, MediaProcessor};
use super::{
    ImageEncoding, ImageInput, ImageOutput, Layer,
    client::{LocalRequest, private},
    diagnostic::*,
};
use crate::{Canvas, MediaError};
/// Source fitting rule applied before layers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Framing {
    /// Center entire picture with padding.
    #[default]
    Contain,
    /// Fill canvas and center-crop.
    Cover,
}
/// Rectangle in encoded source pixels, with a top-left origin.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Rect {
    /// x in source pixels.
    pub x: u32,
    /// y in source pixels.
    pub y: u32,
    /// width in source pixels.
    pub width: u32,
    /// height in source pixels.
    pub height: u32,
}
impl Rect {
    /// Constructs a rectangle from its origin and dimensions.
    pub fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

/// Target size and framing for a fitted image.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Fit {
    /// Exact output size.
    pub canvas: Canvas,
    /// How to fit the source.
    pub framing: Framing,
}
impl Fit {
    /// Fits the entire source inside the box.
    pub fn contain(width: u32, height: u32) -> Self {
        Self::new(Canvas::exact(width, height), Framing::Contain)
    }
    /// Crops to fill the box.
    pub fn cover(width: u32, height: u32) -> Self {
        Self::new(Canvas::exact(width, height), Framing::Cover)
    }

    /// Constructs the required inputs for Fit.
    pub fn new(canvas: Canvas, framing: Framing) -> Self {
        Self { canvas, framing }
    }
}
#[derive(Debug)]
pub(super) enum Base<'a> {
    Image(ImageInput<'a>),
    Blank(Canvas),
}
/// Renders one transformed still; defaults to RGBA PNG.
#[derive(Debug)]
#[non_exhaustive]
pub struct RenderImage<'a> {
    /// Source still.
    pub(super) base: Base<'a>,
    /// Destination for the verified encoded still.
    pub output: ImageOutput<'a>,
    /// Output codec and encoding controls.
    pub encoding: ImageEncoding,
    /// Crop in source coordinates.
    pub crop: Option<Rect>,
    /// Output canvas and framing.
    pub fit: Option<Fit>,
    /// Layers composited in insertion order after crop and fit.
    pub(super) layers: Vec<Layer<'a>>,
}
impl<'a> RenderImage<'a> {
    /// Constructs the required inputs for RenderImage.
    pub fn new(input: impl Into<ImageInput<'a>>, output: impl Into<ImageOutput<'a>>) -> Self {
        Self::from_base(Base::Image(input.into()), output)
    }
    /// Starts with a transparent canvas of 1–8192 pixels per axis.
    pub fn blank(canvas: Canvas, output: impl Into<ImageOutput<'a>>) -> Self {
        Self::from_base(Base::Blank(canvas), output)
    }
    /// Returns the original input for a source-backed render.
    pub fn input(&self) -> Option<ImageInput<'a>> {
        match self.base {
            Base::Image(input) => Some(input),
            _ => None,
        }
    }
    /// Returns the initial transparent canvas, before any crop or fit.
    pub fn blank_canvas(&self) -> Option<Canvas> {
        match self.base {
            Base::Blank(c) => Some(c),
            Base::Image(_) => None,
        }
    }
    /// Borrows the layers in paint order.
    pub fn layers(&self) -> &[Layer<'a>] {
        &self.layers
    }
    fn from_base(base: Base<'a>, output: impl Into<ImageOutput<'a>>) -> Self {
        Self {
            base,
            output: output.into(),
            encoding: ImageEncoding::Png,
            crop: None,
            fit: None,
            layers: Vec::new(),
        }
    }
    /// Selects an output encoding independent of the destination filename.
    pub fn with_encoding(mut self, encoding: ImageEncoding) -> Self {
        self.encoding = encoding;
        self
    }
    /// Crop in source coordinates.
    pub fn with_crop(mut self, value: Rect) -> Self {
        self.crop = Some(value);
        self
    }
    /// Adds an image or text layer on top of the layers already added.
    pub fn with_layer(mut self, layer: Layer<'a>) -> Self {
        self.layers.push(layer);
        self
    }
}
impl private::Sealed for RenderImage<'_> {}
impl LocalRequest for RenderImage<'_> {
    type Output = ();
}
#[cfg(feature = "ffmpeg")]
impl ExecuteLocal<RenderImage<'_>> for MediaProcessor {
    async fn execute(&self, req: RenderImage<'_>) -> Result<(), MediaError> {
        super::still::render(Some(self), req).await
    }
}

impl RenderImage<'_> {
    /// Fits the cropped source onto an exact output canvas.
    pub fn with_fit(mut self, fit: Fit) -> Self {
        self.fit = Some(fit);
        self
    }
}
pub(crate) fn invalid(op: &'static str, msg: &str) -> MediaError {
    LocalMediaDiagnostic::new(LocalStage::Validation, LocalIssue::InvalidRequest).error(op, msg)
}
/// Shared outer limit for explicit still canvases and shaped text.
pub(super) const STILL_EDGE: u32 = 8192;

pub(super) fn still_size(canvas: Canvas, op: &'static str) -> Result<(u32, u32), MediaError> {
    let (w, h) = (canvas.width, canvas.height);
    if !(1..=STILL_EDGE).contains(&w) || !(1..=STILL_EDGE).contains(&h) {
        return Err(invalid(
            op,
            &format!("still canvas must be 1–{STILL_EDGE} pixels per axis"),
        ));
    }
    super::still_codec::buffer_limit(w, h, 4)
        .map_err(|e| super::still_codec::failure(op, LocalStage::Validation, None, e))?;
    Ok((w, h))
}
#[cfg(feature = "ffmpeg")]
/// Check thumbnail and video bounds, including even video dimensions required by the pixel format.
pub(super) fn size(
    canvas: Canvas,
    video: bool,
    op: &'static str,
) -> Result<(u32, u32), MediaError> {
    let (w, h) = (canvas.width, canvas.height);
    if [w, h]
        .into_iter()
        .any(|v| v == 0 || v > 4096 || (video && v % 2 != 0))
    {
        return Err(invalid(
            op,
            "canvas must be 1–4096 pixels per axis; video dimensions must be even",
        ));
    }
    Ok((w, h))
}
/// Fits into the given bounds in square display pixels, rounding to the nearest multiple.
/// The explicit dimensions also work on FFmpeg builds predating scale's reset_sar option.
#[cfg(feature = "ffmpeg")]
/// FFmpeg truncates its SAR-adjusted input width when passing it to integer av_rescale.
pub(super) fn contain_scale(width: &str, height: &str, multiple: u32) -> String {
    let scaled_w = format!("round(({height})*trunc(iw*sar)/(ih*{multiple}))*{multiple}");
    let scaled_h = format!("round(({width})*ih/trunc(iw*sar*{multiple}))*{multiple}");
    format!("scale=w='min({width},{scaled_w})':h='min({height},{scaled_h})',setsar=1")
}
