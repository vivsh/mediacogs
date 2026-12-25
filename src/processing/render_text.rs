#[cfg(feature = "ffmpeg")]
use super::MediaProcessor;
use super::{
    Anchor, ExecuteLocal, Font, ImageEncoding, ImageOutput, ImageProcessor, Size,
    client::{LocalRequest, private},
    still, text_layout,
};
use crate::{Canvas, MediaError};

/// Behavior when the shaped text exceeds its box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextOverflow {
    /// Report overflow without publishing a partial result.
    #[default]
    Error,
    /// Reduce the font size, failing if even the minimum does not fit.
    Shrink {
        /// Smallest permitted font size in pixels.
        min_size: u32,
    },
    /// Clip at the box edges according to alignment.
    Clip,
}
/// Face style selected from the bundled or caller-supplied font.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum FontStyle {
    /// Upright face.
    #[default]
    Normal,
    /// Italic face.
    Italic,
    /// Oblique face.
    Oblique,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Outline {
    pub color: [u8; 4],
    pub width: u32,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Shadow {
    pub color: [u8; 4],
    pub offset: (i32, i32),
    pub blur: u32,
}

/// Shared text shaping, layout and decoration options. Font data is borrowed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextBox<'a> {
    pub(super) font: Option<Font<'a>>,
    pub(super) size: Size,
    pub(super) color: [u8; 4],
    pub(super) weight: Option<u16>,
    pub(super) style: Option<FontStyle>,
    pub(super) width: Option<Size>,
    pub(super) height: Option<Size>,
    pub(super) alignment: Anchor,
    pub(super) line_spacing: f32,
    pub(super) letter_spacing_em: f32,
    pub(super) padding: (u32, u32),
    pub(super) overflow: TextOverflow,
    pub(super) outline: Option<Outline>,
    pub(super) shadow: Option<Shadow>,
}

impl Default for TextBox<'_> {
    fn default() -> Self {
        Self {
            font: None,
            size: Size::pixels(32),
            color: [255; 4],
            weight: None,
            style: None,
            width: None,
            height: None,
            alignment: Anchor::TopLeft,
            line_spacing: 1.4,
            letter_spacing_em: 0.0,
            padding: (0, 0),
            overflow: TextOverflow::Error,
            outline: None,
            shadow: None,
        }
    }
}

impl<'a> TextBox<'a> {
    /// Uses bundled fonts, white at 32 pixels, and transparent surroundings.
    pub fn tight() -> Self {
        Self::default()
    }
    /// Wraps within this outer width, including padding and effects. Height follows the content.
    pub fn wrapped(width: impl Into<Size>) -> Self {
        Self {
            width: Some(width.into()),
            ..Self::tight()
        }
    }
    /// Wraps inside a fixed outer box. Percentage dimensions require a parent canvas.
    pub fn fixed(width: impl Into<Size>, height: impl Into<Size>) -> Self {
        Self {
            height: Some(height.into()),
            ..Self::wrapped(width)
        }
    }
    /// Insets the text and its effects from both edges of each axis.
    pub fn with_padding(mut self, horizontal: u32, vertical: u32) -> Self {
        self.padding = (horizontal, vertical);
        self
    }
    /// Controls overflow. The default rejects clipping.
    pub fn with_overflow(mut self, overflow: TextOverflow) -> Self {
        self.overflow = overflow;
        self
    }
    /// Selects a custom font file or borrowed font bytes. Without explicit weight
    /// or style, the first matching face supplies its own defaults.
    pub fn with_font(mut self, font: Font<'a>) -> Self {
        self.font = Some(font);
        self
    }
    /// Sets font size. Relative sizes require a resolved canvas.
    pub fn with_font_size(mut self, size: impl Into<Size>) -> Self {
        self.size = size.into();
        self
    }
    /// Sets the RGBA glyph fill color. The outline and shadow retain their own opacity.
    pub fn with_color(mut self, color: [u8; 4]) -> Self {
        self.color = color;
        self
    }
    /// Selects a supported font weight from 1 through 1000.
    pub fn with_weight(mut self, weight: u16) -> Self {
        self.weight = Some(weight);
        self
    }
    /// Selects a face style supported by the font.
    pub fn with_font_style(mut self, style: FontStyle) -> Self {
        self.style = Some(style);
        self
    }
    /// Aligns lines inside the layout.
    pub fn with_alignment(mut self, alignment: Anchor) -> Self {
        self.alignment = alignment;
        self
    }
    /// Sets line height as a positive multiplier of font size.
    pub fn with_line_spacing(mut self, multiplier: f32) -> Self {
        self.line_spacing = multiplier;
        self
    }
    /// Sets glyph tracking in em.
    pub fn with_letter_spacing_em(mut self, spacing: f32) -> Self {
        self.letter_spacing_em = spacing;
        self
    }
    /// Draws a glyph outline, with a width of at most 32 pixels.
    pub fn with_outline(mut self, color: [u8; 4], width: u32) -> Self {
        self.outline = Some(Outline { color, width });
        self
    }

    /// Offsets and blurs a shadow behind the glyphs. Blur is at most 32 pixels.
    pub fn with_shadow(mut self, color: [u8; 4], offset: (i32, i32), blur: u32) -> Self {
        self.shadow = Some(Shadow {
            color,
            offset,
            blur,
        });
        self
    }
}

/// Renders styled text to a verified new image file or replaces a caller-owned buffer.
#[derive(Debug)]
pub struct RenderText<'a> {
    text: &'a str,
    output: ImageOutput<'a>,
    style: TextBox<'a>,
    encoding: ImageEncoding,
}
impl<'a> RenderText<'a> {
    /// Renders the text box onto transparency, defaulting to PNG.
    pub fn new(style: TextBox<'a>, text: &'a str, output: impl Into<ImageOutput<'a>>) -> Self {
        Self {
            style,
            text,
            output: output.into(),
            encoding: ImageEncoding::Png,
        }
    }
    /// Sets the output encoding. JPEG flattens transparency onto white.
    pub fn with_encoding(mut self, encoding: ImageEncoding) -> Self {
        self.encoding = encoding;
        self
    }
    /// Borrows the exact layout supplied to this request.
    pub fn layout(&self) -> &TextBox<'a> {
        &self.style
    }
    /// Returns the requested output encoding.
    pub fn encoding(&self) -> ImageEncoding {
        self.encoding
    }
    /// Borrows the source text.
    pub fn text(&self) -> &str {
        self.text
    }
    /// Borrows the publication target without transferring the output buffer.
    pub fn output(&self) -> &ImageOutput<'a> {
        &self.output
    }
    /// Consumes the request and returns its publication target.
    pub fn into_output(self) -> ImageOutput<'a> {
        self.output
    }
}

impl private::Sealed for RenderText<'_> {}
impl LocalRequest for RenderText<'_> {
    type Output = ();
}
impl ExecuteLocal<RenderText<'_>> for ImageProcessor {
    async fn execute(&self, request: RenderText<'_>) -> Result<(), MediaError> {
        render(request).await
    }
}
#[cfg(feature = "ffmpeg")]
impl ExecuteLocal<RenderText<'_>> for MediaProcessor {
    async fn execute(&self, request: RenderText<'_>) -> Result<(), MediaError> {
        render(request).await
    }
}

async fn render(req: RenderText<'_>) -> Result<(), MediaError> {
    const OP: &str = "render_text";
    still::validate_encoding(OP, req.encoding)?;
    let picture = text_layout::prepare(req.text, req.style, None, OP, 0).await?;
    let dimensions = picture.dimensions();
    still::publish(OP, req.output, req.encoding, picture, dimensions).await
}

/// Measures the exact outer pixel canvas using the same shaping rules as rendering.
#[derive(Debug)]
pub struct MeasureText<'a> {
    /// Box and decoration settings.
    pub layout: TextBox<'a>,
    /// Text to shape.
    pub text: &'a str,
}
impl<'a> MeasureText<'a> {
    /// Borrows the exact layout supplied to this request.
    pub fn layout(&self) -> &TextBox<'a> {
        &self.layout
    }
    /// Borrows the source text.
    pub fn text(&self) -> &str {
        self.text
    }
    /// Measures an independent text box. Relative dimensions require a layer instead.
    pub fn new(layout: TextBox<'a>, text: &'a str) -> Self {
        Self { layout, text }
    }
}
impl private::Sealed for MeasureText<'_> {}
impl LocalRequest for MeasureText<'_> {
    type Output = Canvas;
}
impl ExecuteLocal<MeasureText<'_>> for ImageProcessor {
    async fn execute(&self, req: MeasureText<'_>) -> Result<Canvas, MediaError> {
        text_layout::measure(req.text, req.layout).await
    }
}
#[cfg(feature = "ffmpeg")]
impl ExecuteLocal<MeasureText<'_>> for MediaProcessor {
    async fn execute(&self, req: MeasureText<'_>) -> Result<Canvas, MediaError> {
        text_layout::measure(req.text, req.layout).await
    }
}
