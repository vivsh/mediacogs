#[cfg(feature = "ffmpeg")]
use super::MediaProcessor;
use super::{
    Anchor, Execute, Font, ImageProcessor, Size,
    client::{Request, private},
    text_layout,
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
    /// Returns the selected custom font, if any.
    pub fn get_font(&self) -> Option<Font<'a>> {
        self.font
    }
    /// Returns the specified font size, which may be relative to the parent.
    pub fn get_font_size(&self) -> Size {
        self.size
    }
    /// Returns the glyph fill color.
    pub fn get_color(&self) -> [u8; 4] {
        self.color
    }
    /// Returns the explicit font weight, if any.
    pub fn get_weight(&self) -> Option<u16> {
        self.weight
    }
    /// Returns the explicit font style, if any.
    pub fn get_font_style(&self) -> Option<FontStyle> {
        self.style
    }
    /// Returns the optional outer width and height.
    pub fn bounds(&self) -> (Option<Size>, Option<Size>) {
        (self.width, self.height)
    }
    /// Returns the alignment of lines inside the text box.
    pub fn get_align(&self) -> Anchor {
        self.alignment
    }
    /// Returns the line-height multiplier.
    pub fn get_line_spacing(&self) -> f32 {
        self.line_spacing
    }
    /// Returns extra spacing between letters in em.
    pub fn get_letter_spacing_em(&self) -> f32 {
        self.letter_spacing_em
    }
    /// Returns the horizontal and vertical padding in pixels.
    pub fn get_padding(&self) -> (u32, u32) {
        self.padding
    }
    /// Returns the selected overflow policy.
    pub fn get_overflow(&self) -> TextOverflow {
        self.overflow
    }
    /// Returns the outline color and width in pixels, if enabled.
    pub fn get_outline(&self) -> Option<([u8; 4], u32)> {
        self.outline.map(|outline| (outline.color, outline.width))
    }
    /// Returns the shadow color, pixel offset and blur radius, if enabled.
    pub fn get_shadow(&self) -> Option<([u8; 4], (i32, i32), u32)> {
        self.shadow
            .map(|shadow| (shadow.color, shadow.offset, shadow.blur))
    }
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
    #[must_use]
    pub fn padding(mut self, horizontal: u32, vertical: u32) -> Self {
        self.padding = (horizontal, vertical);
        self
    }
    /// Controls overflow. The default rejects clipping.
    #[must_use]
    pub fn overflow(mut self, overflow: TextOverflow) -> Self {
        self.overflow = overflow;
        self
    }
    /// Selects a custom font file or borrowed font bytes. Without explicit weight
    /// or style, the first matching face supplies its own defaults.
    #[must_use]
    pub fn font(mut self, font: Font<'a>) -> Self {
        self.font = Some(font);
        self
    }
    /// Sets font size. Relative sizes require a resolved canvas.
    #[must_use]
    pub fn font_size(mut self, size: impl Into<Size>) -> Self {
        self.size = size.into();
        self
    }
    /// Sets the RGBA glyph fill color. The outline and shadow retain their own opacity.
    #[must_use]
    pub fn color(mut self, color: [u8; 4]) -> Self {
        self.color = color;
        self
    }
    /// Selects a supported font weight from 1 through 1000.
    #[must_use]
    pub fn weight(mut self, weight: u16) -> Self {
        self.weight = Some(weight);
        self
    }
    /// Selects a face style supported by the font.
    #[must_use]
    pub fn font_style(mut self, style: FontStyle) -> Self {
        self.style = Some(style);
        self
    }
    /// Aligns lines inside the layout.
    #[must_use]
    pub fn align(mut self, alignment: Anchor) -> Self {
        self.alignment = alignment;
        self
    }
    /// Sets line height as a positive multiplier of font size.
    #[must_use]
    pub fn line_spacing(mut self, multiplier: f32) -> Self {
        self.line_spacing = multiplier;
        self
    }
    /// Sets glyph tracking in em.
    #[must_use]
    pub fn letter_spacing_em(mut self, spacing: f32) -> Self {
        self.letter_spacing_em = spacing;
        self
    }
    /// Draws a glyph outline, with a width of at most 32 pixels.
    #[must_use]
    pub fn outline(mut self, color: [u8; 4], width: u32) -> Self {
        self.outline = Some(Outline { color, width });
        self
    }

    /// Offsets and blurs a shadow behind the glyphs. Blur is at most 32 pixels.
    #[must_use]
    pub fn shadow(mut self, color: [u8; 4], offset: (i32, i32), blur: u32) -> Self {
        self.shadow = Some(Shadow {
            color,
            offset,
            blur,
        });
        self
    }
}

/// Borrowed text and its reusable shaping and layout instructions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Text<'a> {
    text: &'a str,
    style: TextBox<'a>,
}
impl<'a> Text<'a> {
    /// Builds a text composition. Shaping and font checks happen during execution.
    pub fn new(text: &'a str, style: TextBox<'a>) -> Self {
        Self { text, style }
    }
    /// Returns the source text.
    pub fn text(&self) -> &'a str {
        self.text
    }
    /// Returns the requested layout.
    pub fn style(&self) -> TextBox<'a> {
        self.style
    }
    /// Measures the outer bounds using the same layout as rendering.
    pub fn measure(&self) -> MeasureText<'_> {
        MeasureText { text: self }
    }
}
impl<'a> From<Text<'a>> for super::Layer<'a> {
    fn from(text: Text<'a>) -> Self {
        Self::new(super::layer::Content::Text(text))
    }
}

/// Measures the exact outer pixel canvas using the same shaping rules as rendering.
#[derive(Debug)]
pub struct MeasureText<'a> {
    text: &'a Text<'a>,
}
impl<'a> MeasureText<'a> {
    /// Borrows the text composition being measured.
    pub fn composition(&self) -> &'a Text<'a> {
        self.text
    }
    /// Borrows the exact layout supplied to this request.
    pub fn layout(&self) -> &TextBox<'a> {
        &self.text.style
    }
    /// Borrows the source text.
    pub fn text(&self) -> &str {
        self.text.text
    }
}
impl private::Sealed for MeasureText<'_> {}
impl Request for MeasureText<'_> {
    type Output = Canvas;
    const OPERATION: &'static str = "measure_text";
}
impl Execute<MeasureText<'_>> for ImageProcessor {
    async fn execute(&self, req: MeasureText<'_>) -> Result<Canvas, MediaError> {
        text_layout::measure(req.text.text, req.text.style).await
    }
}
#[cfg(feature = "ffmpeg")]
impl Execute<MeasureText<'_>> for MediaProcessor {
    async fn execute(&self, req: MeasureText<'_>) -> Result<Canvas, MediaError> {
        text_layout::measure(req.text.text, req.text.style).await
    }
}
