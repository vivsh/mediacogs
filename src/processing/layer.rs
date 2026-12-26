//! Shared geometry and raster preparation for still-image and video layers.
#[cfg(feature = "ffmpeg")]
use super::MediaProcessor;
use super::{
    Blend, Fit, ImageInput, Stage, Text, TextBox, layer_transform::Transform, still, still_codec,
};
use crate::MediaError;
use image::RgbaImage;
use std::{fmt, path::Path};

/// A point shared by the output canvas and the layer bounds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Anchor {
    /// Upper left.
    #[default]
    TopLeft,
    /// Middle of the upper edge.
    TopCenter,
    /// Upper right.
    TopRight,
    /// Middle of the left edge.
    CenterLeft,
    /// Center of both axes.
    Center,
    /// Middle of the right edge.
    CenterRight,
    /// Lower left.
    BottomLeft,
    /// Middle of the lower edge.
    BottomCenter,
    /// Lower right.
    BottomRight,
}

impl Anchor {
    /// Aligns the same point of the layer and canvas, rounding centering toward the upper left.
    pub(super) fn position(self, (w, h): (u32, u32), (lw, lh): (u32, u32)) -> (i64, i64) {
        use Anchor::*;
        let x = i64::from(w) - i64::from(lw);
        let y = i64::from(h) - i64::from(lh);
        match self {
            TopLeft => (0, 0),
            TopCenter => (x.div_euclid(2), 0),
            TopRight => (x, 0),
            CenterLeft => (0, y.div_euclid(2)),
            Center => (x.div_euclid(2), y.div_euclid(2)),
            CenterRight => (x, y.div_euclid(2)),
            BottomLeft => (0, y),
            BottomCenter => (x.div_euclid(2), y),
            BottomRight => (x, y),
        }
    }
}

/// Size in output pixels or a percentage of the final canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum Size {
    /// Exact pixel count.
    Pixels(u32),
    /// Percentage of the canvas width.
    WidthPercent(f32),
    /// Percentage of the canvas height.
    HeightPercent(f32),
    /// Percentage of the shorter canvas edge.
    ShortEdgePercent(f32),
}

impl Size {
    /// Sets an absolute size in pixels.
    pub fn pixels(value: u32) -> Self {
        Self::Pixels(value)
    }

    /// Sets a size relative to the output width. For example, 12 means 12 percent.
    pub fn width_percent(value: f32) -> Self {
        Self::WidthPercent(value)
    }

    /// Sets a size relative to the output height.
    pub fn height_percent(value: f32) -> Self {
        Self::HeightPercent(value)
    }

    /// Sets a size relative to the shorter of the output's two sides.
    pub fn short_edge_percent(value: f32) -> Self {
        Self::ShortEdgePercent(value)
    }

    pub(super) fn resolve(self, (w, h): (u32, u32), max: u32) -> Option<u32> {
        let pct = |axis, percent| f64::from(axis) * f64::from(percent) / 100.0;
        let pixels = match self {
            Self::Pixels(px) => f64::from(px),
            Self::WidthPercent(p) => pct(w, p),
            Self::HeightPercent(p) => pct(h, p),
            Self::ShortEdgePercent(p) => pct(w.min(h), p),
        };
        (pixels > 0.0 && pixels <= f64::from(max)).then(|| pixels.round().max(1.0) as u32)
    }
}

impl From<u32> for Size {
    fn from(value: u32) -> Self {
        Self::Pixels(value)
    }
}
/// Caller-supplied OpenType or TrueType font for a text layer.
#[derive(Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Font<'a> {
    /// Read the local font file during execution.
    File(&'a Path),
    /// Borrow encoded font bytes through execution.
    Bytes(&'a [u8]),
}

impl fmt::Debug for Font<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File(path) => f.debug_tuple("File").field(path).finish(),
            Self::Bytes(bytes) => f.debug_struct("Bytes").field("len", &bytes.len()).finish(),
        }
    }
}

impl<'a> Font<'a> {
    /// Selects a local OpenType or TrueType file.
    pub fn file(path: &'a Path) -> Self {
        Self::File(path)
    }

    /// Selects encoded OpenType or TrueType bytes.
    pub fn bytes(bytes: &'a [u8]) -> Self {
        Self::Bytes(bytes)
    }
}

/// Two-stop gradient in nonlinear SDR RGB, interpolated with premultiplied alpha.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gradient {
    from: [u8; 4],
    to: [u8; 4],
    angle: Option<f32>,
}
impl Gradient {
    /// Runs edge to edge. Zero degrees points right, positive angles turn clockwise.
    pub fn linear(from: [u8; 4], to: [u8; 4], degrees: f32) -> Self {
        Self {
            from,
            to,
            angle: Some(degrees),
        }
    }
    /// Radiates from the center to the nearest edge.
    pub fn radial(inner: [u8; 4], outer: [u8; 4]) -> Self {
        Self {
            from: inner,
            to: outer,
            angle: None,
        }
    }
    fn render(self, w: u32, h: u32) -> RgbaImage {
        let (cx, cy) = ((w - 1) as f32 / 2., (h - 1) as f32 / 2.);
        let axis = self.angle.map(|a| a.to_radians().sin_cos());
        let [r, g, b, a] = self.from.map(f32::from);
        let [rr, gg, bb, aa] = self.to.map(f32::from);
        RgbaImage::from_fn(w, h, |x, y| {
            let (x, y) = (x as f32 - cx, y as f32 - cy);
            let t = match axis {
                Some((sin, cos)) => {
                    0.5 + 0.5 * (x * cos + y * sin)
                        / (cx * cos.abs() + cy * sin.abs()).max(f32::EPSILON)
                }
                None => x.hypot(y) / cx.min(cy).max(0.5),
            }
            .clamp(0., 1.);
            let alpha = a * (1. - t) + aa * t;
            let mix = |v: f32, u: f32| {
                ((v * a * (1. - t) + u * aa * t) / alpha.max(f32::EPSILON)).round() as u8
            };
            image::Rgba([mix(r, rr), mix(g, gg), mix(b, bb), alpha.round() as u8])
        })
    }
}
/// How a layer obtains its fitted dimensions.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Sizing {
    /// Intrinsic size for sources and a full canvas for fills.
    #[default]
    Natural,
    /// Scale an image or moving source to a width, preserving display aspect.
    Width(Size),
    /// Fit within explicit dimensions.
    Fit(Fit),
    /// Fit within the parent canvas.
    Parent(super::Framing),
}

/// The source painted by a layer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Content<'a> {
    /// Encoded image.
    Image(ImageInput<'a>),
    /// Text with its own sizing and layout.
    Text(Text<'a>),
    /// Solid RGBA fill.
    Color([u8; 4]),
    /// Procedural gradient fill.
    Gradient(Gradient),
    /// Caption track with layer-relative frame cues.
    #[cfg(feature = "ffmpeg")]
    Subtitles {
        /// Ordered cues.
        cues: &'a [super::Cue<'a>],
        /// Shared cue layout.
        style: TextBox<'a>,
    },
    /// Moving footage on the output frame clock.
    #[cfg(feature = "ffmpeg")]
    Video {
        /// Local source.
        path: &'a Path,
        /// First selected frame after normalizing the source cadence.
        offset_frames: u32,
    },
}

/// One ordered image, text or video layer. Starts at the top left at full opacity.
#[derive(Clone, Debug, PartialEq)]
pub struct Layer<'a> {
    pub(super) content: Content<'a>,
    sizing: Sizing,
    pub(super) mask: Option<super::Mask<'a>>,
    #[cfg(feature = "ffmpeg")]
    pub(super) motion: Option<super::Motion<'a>>,
    anchor: Anchor,
    offset: (i32, i32),
    pub(super) opacity: f32,
    #[cfg(feature = "ffmpeg")]
    pub(super) range: Option<std::ops::Range<u32>>,
    pub(super) radius: u32,
    pub(super) transform: Transform,
    pub(super) blend: Blend,
    #[cfg(feature = "ffmpeg")]
    pub(super) fade_in: u32,
    #[cfg(feature = "ffmpeg")]
    pub(super) fade_out: u32,
}

impl<'a> Layer<'a> {
    pub(super) fn new(content: Content<'a>) -> Self {
        Self {
            content,
            sizing: Sizing::Natural,
            mask: None,
            #[cfg(feature = "ffmpeg")]
            motion: None,
            anchor: Anchor::TopLeft,
            offset: (0, 0),
            opacity: 1.0,
            #[cfg(feature = "ffmpeg")]
            range: None,
            radius: 0,
            blend: Blend::Normal,
            #[cfg(feature = "ffmpeg")]
            fade_in: 0,
            #[cfg(feature = "ffmpeg")]
            fade_out: 0,
            transform: Transform::default(),
        }
    }

    /// Adds a still image from a file or encoded bytes. Uses its display size by default.
    pub fn image(input: impl Into<ImageInput<'a>>) -> Self {
        Self::new(Content::Image(input.into()))
    }

    /// Adds a silent moving picture to a video.
    #[cfg(feature = "ffmpeg")]
    pub fn video(path: &'a (impl AsRef<Path> + ?Sized), offset_frames: u32) -> Self {
        Self::new(Content::Video {
            path: path.as_ref(),
            offset_frames,
        })
    }
    /// Limits visibility to a half-open range of output frames.
    #[cfg(feature = "ffmpeg")]
    #[must_use]
    pub fn during(mut self, frames: std::ops::Range<u32>) -> Self {
        self.range = Some(frames);
        self
    }
    /// Fills the canvas or an explicit fit box with a solid RGBA color.
    pub fn color(color: [u8; 4]) -> Self {
        Self::new(Content::Color(color))
    }
    /// Fills the canvas or an explicit fit box with a gradient.
    pub fn gradient(gradient: Gradient) -> Self {
        Self::new(Content::Gradient(gradient))
    }
    /// Rounds corners in pixels after sizing and before transforms.
    #[must_use]
    pub fn radius(mut self, radius: u32) -> Self {
        self.radius = radius;
        self
    }
    /// Selects the one sizing rule for this layer.
    #[must_use]
    pub fn sizing(mut self, value: Sizing) -> Self {
        self.sizing = value;
        self
    }
    /// Returns the selected sizing rule.
    pub fn get_sizing(&self) -> Sizing {
        self.sizing
    }
    /// Borrows the source supplied for this layer.
    pub fn content(&self) -> &Content<'a> {
        &self.content
    }
    /// Returns the selected canvas anchor.
    pub fn get_anchor(&self) -> Anchor {
        self.anchor
    }
    /// Returns the offset from the anchor in signed output pixels.
    pub fn get_offset(&self) -> (i32, i32) {
        self.offset
    }
    /// Returns the requested opacity multiplier.
    pub fn get_opacity(&self) -> f32 {
        self.opacity
    }
    /// Returns the selected blend.
    pub fn get_blend(&self) -> Blend {
        self.blend
    }
    /// Returns the requested corner radius in pixels.
    pub fn get_radius(&self) -> u32 {
        self.radius
    }
    /// Borrows the requested alpha mask.
    pub fn get_mask(&self) -> Option<&super::Mask<'a>> {
        self.mask.as_ref()
    }
    /// Returns the requested clockwise rotation in degrees.
    pub fn get_rotate_degrees(&self) -> f64 {
        self.transform.rotation
    }
    /// Returns the requested horizontal and vertical shear in degrees.
    pub fn get_shear_degrees(&self) -> (f64, f64) {
        self.transform.shear
    }
    /// Returns whether horizontal flip is enabled.
    pub fn is_flipped_horizontal(&self) -> bool {
        self.transform.horizontal_flip
    }
    /// Returns whether vertical flip is enabled.
    pub fn is_flipped_vertical(&self) -> bool {
        self.transform.vertical_flip
    }
    /// Borrows the requested interval in final output frames.
    #[cfg(feature = "ffmpeg")]
    pub fn get_during(&self) -> Option<&std::ops::Range<u32>> {
        self.range.as_ref()
    }
    /// Borrows the requested animation curves.
    #[cfg(feature = "ffmpeg")]
    pub fn get_motion(&self) -> Option<&super::Motion<'a>> {
        self.motion.as_ref()
    }
    /// Returns the fade-in length in frames.
    #[cfg(feature = "ffmpeg")]
    pub fn get_fade_in(&self) -> u32 {
        self.fade_in
    }
    /// Returns the fade-out length in frames.
    #[cfg(feature = "ffmpeg")]
    pub fn get_fade_out(&self) -> u32 {
        self.fade_out
    }

    pub(super) fn resolved_fit(&self, (w, h): (u32, u32)) -> Option<Fit> {
        match self.sizing {
            Sizing::Fit(fit) => Some(fit),
            Sizing::Parent(framing) => Some(Fit::new(crate::Canvas::new(w, h), framing)),
            _ => None,
        }
    }
    pub(super) fn width(&self) -> Option<Size> {
        match self.sizing {
            Sizing::Width(width) => Some(width),
            _ => None,
        }
    }
    /// Selects the blend for this layer.
    #[must_use]
    pub fn blend(mut self, blend: Blend) -> Self {
        self.blend = blend;
        self
    }

    /// Fades in over the first frames of the active layer. Zero disables the fade.
    #[cfg(feature = "ffmpeg")]
    #[must_use]
    pub fn fade_in(mut self, frames: u32) -> Self {
        self.fade_in = frames;
        self
    }

    /// Fades out over the last frames of the active layer. Zero disables the fade.
    #[cfg(feature = "ffmpeg")]
    #[must_use]
    pub fn fade_out(mut self, frames: u32) -> Self {
        self.fade_out = frames;
        self
    }

    #[cfg(feature = "ffmpeg")]
    pub(super) fn anchor_offset(&self) -> (Anchor, (i32, i32)) {
        (self.anchor, self.offset)
    }
    pub(super) fn placement(&self, canvas: (u32, u32), layer: (u32, u32)) -> (i64, i64) {
        let (x, y) = self.anchor.position(canvas, layer);
        #[cfg(feature = "ffmpeg")]
        if self.motion.is_some() {
            return (x + i64::from(self.offset.0), y + i64::from(self.offset.1));
        }
        (
            (x + i64::from(self.offset.0)).clamp(-i64::from(layer.0), i64::from(canvas.0)),
            (y + i64::from(self.offset.1)).clamp(-i64::from(layer.1), i64::from(canvas.1)),
        )
    }

    /// Static normal layers use framesync to follow the primary picture through EOF.
    #[cfg(feature = "ffmpeg")]
    pub(super) fn needs_clock(&self) -> bool {
        matches!(self.content, Content::Subtitles { .. })
            || self.range.is_some()
            || self.motion.is_some()
            || matches!(self.mask, Some(super::Mask::Video { .. }))
            || self.fade_in != 0
            || self.fade_out != 0
            || self.blend != Blend::Normal
            || matches!(self.content, Content::Video { .. })
    }

    pub(super) fn validate(&self) -> Result<(), &'static str> {
        if !(0.0..=1.0).contains(&self.opacity) {
            return Err("layer opacity must be between zero and one");
        }
        self.transform.validate()?;
        if let Some(super::Mask::ChromaKey {
            similarity,
            softness,
            ..
        }) = self.mask
            && (!(0.0..=1.).contains(&similarity) || !(0.0..=1.).contains(&softness))
        {
            return Err("invalid chroma key radius or softness");
        }
        if let Content::Gradient(g) = self.content
            && g.angle.is_some_and(|a| !a.is_finite())
        {
            return Err("gradient angle must be finite");
        }
        if matches!(self.content, Content::Text(..)) && self.sizing != Sizing::Natural {
            return Err("use the text box to size text");
        }
        if matches!(self.content, Content::Color(_) | Content::Gradient(_))
            && matches!(self.sizing, Sizing::Width(_))
        {
            return Err("a fill needs a two-dimensional fit box");
        }
        Ok(())
    }
    /// Shapes the supplied text inside this box.
    pub fn text(text: &'a str, layout: TextBox<'a>) -> Self {
        Self::new(Content::Text(Text::new(text, layout)))
    }
    /// Aligns the matching points of the transformed layer bounds and final output canvas.
    #[must_use]
    pub fn anchor(mut self, anchor: Anchor) -> Self {
        self.anchor = anchor;
        self
    }

    /// Offsets from the anchor in pixels. Positive values move right and down.
    /// The output clips pixels beyond the canvas.
    #[must_use]
    pub fn offset(mut self, x: i32, y: i32) -> Self {
        self.offset = (x, y);
        self
    }

    /// Multiplies the alpha of this layer by a value from zero to one.
    #[must_use]
    pub fn opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }

    /// Rotates the sized layer around its center, after flips and shear.
    /// Angles must be finite. Positive degrees turn clockwise.
    #[must_use]
    pub fn rotate_degrees(mut self, degrees: f64) -> Self {
        self.transform.rotation = degrees;
        self
    }

    /// Mirrors the sized layer left to right before shear and rotation.
    #[must_use]
    pub fn flip_horizontal(mut self) -> Self {
        self.transform.horizontal_flip = true;
        self
    }

    /// Mirrors the sized layer top to bottom before shear and rotation.
    #[must_use]
    pub fn flip_vertical(mut self) -> Self {
        self.transform.vertical_flip = true;
        self
    }

    /// Shears the sized layer around its center after flips and before rotation.
    /// Positive horizontal shear shifts the lower edge to the right. Positive vertical shear
    /// moves the right edge down. Each angle must be strictly between -90 and 90
    /// degrees, and the combination must keep both axes distinct.
    #[must_use]
    pub fn shear_degrees(mut self, horizontal: f64, vertical: f64) -> Self {
        self.transform.shear = (horizontal, vertical);
        self
    }
}
/// A raster and its top-left offset in output pixels, owned for one render.
pub(super) struct PreparedLayer {
    pub pixels: RgbaImage,
    pub x: i64,
    pub y: i64,
}

/// Decodes or rasterizes one layer using shared rules for both processors.
pub(super) async fn prepare(
    #[cfg(feature = "ffmpeg")] processor: Option<&MediaProcessor>,
    layer: &Layer<'_>,
    canvas: (u32, u32),
    op: &'static str,
    index: usize,
) -> Result<PreparedLayer, MediaError> {
    let invalid = |reason: &str| super::image::invalid(op, reason).with_local_input_index(index);
    let transform = layer.transform;
    let fit = layer.resolved_fit(canvas);
    let pixels = match layer.content {
        Content::Image(input) => {
            let width = layer
                .width()
                .map(|width| {
                    width
                        .resolve(canvas, super::image::STILL_EDGE)
                        .ok_or_else(|| invalid("layer width must resolve to 1–8192 pixels"))
                })
                .transpose()?;
            let fit = fit
                .as_ref()
                .map(|fit| {
                    let dimensions = super::image::still_size(fit.canvas, op)
                        .map_err(|e| e.with_local_input_index(index))?;
                    Ok::<_, MediaError>((dimensions, fit.framing))
                })
                .transpose()?;
            prepare_image(
                #[cfg(feature = "ffmpeg")]
                processor,
                input,
                width,
                fit,
                op,
                index,
            )
            .await?
        }
        Content::Text(text) => {
            super::text_layout::prepare(text.text(), text.style(), Some(canvas), op, index).await?
        }
        Content::Color(c) => {
            fill(canvas, fit, op, index, move |w, h| {
                RgbaImage::from_pixel(w, h, image::Rgba(c))
            })
            .await?
        }
        Content::Gradient(g) => fill(canvas, fit, op, index, move |w, h| g.render(w, h)).await?,
        #[cfg(feature = "ffmpeg")]
        Content::Subtitles { .. } => return Err(invalid("subtitle tracks require video output")),
        #[cfg(feature = "ffmpeg")]
        Content::Video { .. } => return Err(invalid("moving layers require a video output")),
    };
    let pixels = if let Some(mask) = layer.mask {
        super::mask::apply(pixels, mask, op, index).await?
    } else {
        pixels
    };
    let opacity = layer.opacity;
    let radius = layer.radius;
    let (w, h) = pixels.dimensions();
    if radius > w.min(h) / 2 {
        return Err(invalid("corner radius exceeds half the shorter edge"));
    }
    let pixels = if radius == 0 && transform.is_identity() && opacity == 1.0 {
        pixels
    } else {
        still_codec::blocking(op, Stage::Render, Some(index), move || {
            let mut pixels = pixels;
            if radius > 0 {
                let r = radius as f32;
                for (i, j, p) in pixels.enumerate_pixels_mut() {
                    let u = (r - (i.min(w - 1 - i) as f32 + 0.5)).max(0.);
                    let v = (r - (j.min(h - 1 - j) as f32 + 0.5)).max(0.);
                    p[3] = (f32::from(p[3]) * (r + 0.5 - u.hypot(v)).clamp(0., 1.)).round() as u8;
                }
            }
            let mut pixels = transform.apply(pixels)?;
            if opacity != 1.0 {
                for pixel in pixels.pixels_mut() {
                    pixel[3] = (f32::from(pixel[3]) * opacity).round() as u8;
                }
            }
            Ok(pixels)
        })
        .await?
    };
    let (x, y) = layer.placement(canvas, pixels.dimensions());
    Ok(PreparedLayer { pixels, x, y })
}

/// Allocates one bounded raster for a procedural fill.
async fn fill(
    canvas: (u32, u32),
    fit: Option<Fit>,
    op: &'static str,
    index: usize,
    paint: impl FnOnce(u32, u32) -> RgbaImage + Send + 'static,
) -> Result<RgbaImage, MediaError> {
    let (w, h) = match fit {
        Some(f) => {
            super::image::still_size(f.canvas, op).map_err(|e| e.with_local_input_index(index))?
        }
        None => canvas,
    };
    still_codec::blocking(op, Stage::Render, Some(index), move || {
        still_codec::buffer_limit(w, h, 4)?;
        Ok(paint(w, h))
    })
    .await
}

/// Preserves display aspect for square-pixel output and uses the media processor's JPEG fallback.
async fn prepare_image(
    #[cfg(feature = "ffmpeg")] processor: Option<&MediaProcessor>,
    input: ImageInput<'_>,
    width: Option<u32>,
    fit: Option<((u32, u32), super::Framing)>,
    op: &'static str,
    index: usize,
) -> Result<RgbaImage, MediaError> {
    let (pixels, sar) = still::decode_with_aspect(
        #[cfg(feature = "ffmpeg")]
        processor,
        input,
        index,
        op,
    )
    .await?;
    still_codec::blocking(op, Stage::Render, Some(index), move || {
        let display_width = (f64::from(pixels.width()) * sar).trunc().max(1.0);
        let w = width.map_or(display_width, f64::from);
        let h = (f64::from(pixels.height()) * w / display_width)
            .round()
            .max(1.0);
        if w > f64::from(u32::MAX) || h > f64::from(u32::MAX) {
            return Err(image::ImageError::Limits(
                image::error::LimitError::from_kind(image::error::LimitErrorKind::DimensionError),
            ));
        }
        let pixels = still::resize(pixels, w as u32, h as u32)?;
        match fit {
            Some(((w, h), framing)) => still::fit(pixels, w, h, framing),
            None => Ok(pixels),
        }
    })
    .await
}
