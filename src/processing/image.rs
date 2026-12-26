use super::{ImageInput, Layer, diagnostic::*};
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
        Self::new(Canvas::new(width, height), Framing::Contain)
    }
    /// Crops to fill the box.
    pub fn cover(width: u32, height: u32) -> Self {
        Self::new(Canvas::new(width, height), Framing::Cover)
    }

    /// Constructs the required inputs for Fit.
    pub fn new(canvas: Canvas, framing: Framing) -> Self {
        Self { canvas, framing }
    }
}
/// Starting pixels of a reusable image composition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageBase<'a> {
    /// Decode the borrowed image when executed.
    Source(ImageInput<'a>),
    /// An exact, transparent canvas.
    Blank(Canvas),
}

/// A still composition that can be exported repeatedly.
#[derive(Clone, Debug)]
pub struct Image<'a> {
    base: ImageBase<'a>,
    crop: Option<Rect>,
    fit: Option<Fit>,
    layers: Vec<Layer<'a>>,
}

impl<'a> Image<'a> {
    /// Builds a composition over an encoded image. Reads the source during execution.
    pub fn open(input: impl Into<ImageInput<'a>>) -> Self {
        Self {
            base: ImageBase::Source(input.into()),
            crop: None,
            fit: None,
            layers: Vec::new(),
        }
    }
    /// Builds a transparent canvas. Dimensions are checked during execution.
    pub fn blank(canvas: Canvas) -> Self {
        Self {
            base: ImageBase::Blank(canvas),
            crop: None,
            fit: None,
            layers: Vec::new(),
        }
    }
    /// Selects a region in source coordinates before fitting.
    #[must_use]
    pub fn crop(mut self, rect: Rect) -> Self {
        self.crop = Some(rect);
        self
    }
    /// Fits the cropped source onto an exact output canvas.
    #[must_use]
    pub fn fit(mut self, fit: Fit) -> Self {
        self.fit = Some(fit);
        self
    }
    /// Appends one layer above the previous layers.
    #[must_use]
    pub fn layer(mut self, layer: impl Into<Layer<'a>>) -> Self {
        self.layers.push(layer.into());
        self
    }
    /// Returns the source or blank canvas before any edits.
    pub fn base(&self) -> ImageBase<'a> {
        self.base
    }
    /// Returns the crop in source coordinates, if specified.
    pub fn get_crop(&self) -> Option<Rect> {
        self.crop
    }
    /// Returns the requested output fit, if specified.
    pub fn get_fit(&self) -> Option<Fit> {
        self.fit
    }
    /// Borrows the layers in paint order.
    pub fn layers(&self) -> &[Layer<'a>] {
        &self.layers
    }
}
pub(crate) fn invalid(op: &'static str, msg: &str) -> MediaError {
    Diagnostic::new(Stage::Validation, Issue::InvalidRequest).error(op, msg)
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
        .map_err(|e| super::still_codec::failure(op, Stage::Validation, None, e))?;
    Ok((w, h))
}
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
