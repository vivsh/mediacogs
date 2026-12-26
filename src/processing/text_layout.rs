//! CPU text shaping and rasterization with an operation-local font database.
use super::{
    Anchor, Font, FontStyle, MeasureText, Request, Size, Stage, TextBox, TextOverflow,
    diagnostic::io_error,
    image::{STILL_EDGE, invalid, still_size},
    still_codec, text_effects,
};
use crate::MediaError;
use cosmic_text::{
    Align, Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, SwashCache, Wrap, fontdb,
};
use image::{Pixel, Rgba, RgbaImage};

const LATIN: &[u8] = include_bytes!("../../assets/fonts/NotoSans.ttf");
const DEVANAGARI: &[u8] = include_bytes!("../../assets/fonts/NotoSansDevanagari.ttf");

/// Loads only bundled or explicitly selected fonts and shapes the caller's text.
pub(super) async fn prepare(
    text: &str,
    style: TextBox<'_>,
    canvas: Option<(u32, u32)>,
    op: &'static str,
    index: usize,
) -> Result<RgbaImage, MediaError> {
    layout(text, style, canvas, op, index, |plan| plan.paint()).await
}
pub(super) async fn measure(text: &str, style: TextBox<'_>) -> Result<crate::Canvas, MediaError> {
    layout(text, style, None, MeasureText::OPERATION, 0, |plan| {
        Ok(crate::Canvas::new(plan.output.0, plan.output.1))
    })
    .await
}
pub(super) fn resolve_box(
    text: &str,
    style: TextBox<'_>,
    canvas: Option<(u32, u32)>,
    op: &'static str,
    index: usize,
) -> Result<(Option<u32>, Option<u32>, u32), MediaError> {
    if text.trim().is_empty() || text.len() > 65_536 {
        return Err(
            invalid(op, "text must contain visible text and fit within 64 KiB")
                .with_local_input_index(index),
        );
    }
    let bad = |message: &str| invalid(op, message).with_local_input_index(index);
    let dim = |s: Size| {
        s.resolve(canvas.unwrap_or_default(), STILL_EDGE).ok_or_else(|| {
            bad("box dimensions must resolve to 1–8192 pixels, relative sizes require a parent canvas")
        })
    };
    let width = style.width.map(dim).transpose()?;
    let height = style.height.map(dim).transpose()?;
    let (cw, ch) = canvas.unwrap_or_default();
    let size = style
        .size
        .resolve((width.unwrap_or(cw), height.unwrap_or(ch)), 4096)
        .ok_or_else(|| {
            bad("font size must resolve to 1–4096 pixels in the box or parent canvas")
        })?;
    if let TextOverflow::Shrink { min_size } = style.overflow
        && !(1..=size).contains(&min_size)
    {
        return Err(bad(
            "minimum font size must be positive and no larger than the initial size",
        ));
    }
    if style.weight.is_some_and(|w| !(1..=1000).contains(&w))
        || !(0.1..=8.0).contains(&style.line_spacing)
        || !(-1.0..=4.0).contains(&style.letter_spacing_em)
    {
        return Err(bad("invalid text weight, line spacing or tracking"));
    }
    Ok((width, height, size))
}

async fn layout<T: Send + 'static>(
    text: &str,
    style: TextBox<'_>,
    canvas: Option<(u32, u32)>,
    op: &'static str,
    index: usize,
    finish: impl FnOnce(Shaped) -> Result<T, MediaError> + Send + 'static,
) -> Result<T, MediaError> {
    let (width, height, size) = resolve_box(text, style, canvas, op, index)?;
    let custom = load_font(style.font, op, index).await?;
    let style = TextBox {
        font: None,
        ..style
    };
    let text = text.to_owned();
    tokio::task::spawn_blocking(move || {
        let margins = text_effects::margins(style, op)?;
        let available = width.map(|w| w.saturating_sub(margins[0] + margins[2]));
        if available == Some(0) || height.is_some_and(|h| h <= margins[1] + margins[3]) {
            return Err(invalid(op, "text padding and effects leave no usable area"));
        }
        let (mut fonts, family, weight, face_style) = resolve_font(custom, style, op)?;
        let attrs = Attrs::new()
            .family(Family::Name(&family))
            .weight(weight)
            .style(face_style)
            .letter_spacing(style.letter_spacing_em);
        let mut attempt = |px| shape(&text, px, style, available, &attrs, &mut fonts, op);
        let mut low = match style.overflow {
            TextOverflow::Shrink { min_size } => min_size,
            _ => size,
        };
        let mut high = size;
        let mut candidate = size;
        let mut best = None;
        while low <= high {
            let Some((buffer, bounds, cache)) = attempt(candidate)? else {
                high = candidate - 1;
                candidate = (low + high) / 2;
                continue;
            };
            let [_, _, w, h] = bounds;
            let outer = (
                w as u32 + margins[0] + margins[2],
                h as u32 + margins[1] + margins[3],
            );
            let output = (width.unwrap_or(outer.0), height.unwrap_or(outer.1));
            if outer.0 <= STILL_EDGE
                && outer.1 <= STILL_EDGE
                && ((outer.0 <= output.0 && outer.1 <= output.1)
                    || style.overflow == TextOverflow::Clip)
            {
                best = Some((buffer, bounds, output, cache));
                low = candidate + 1;
            } else {
                high = candidate - 1;
            }
            candidate = (low + high) / 2;
        }
        let (buffer, bounds, output, cache) = best.ok_or_else(|| {
            invalid(
                op,
                "text exceeds the box or 8192-pixel limit, increase the box or reduce font size",
            )
        })?;
        still_size(crate::Canvas::new(output.0, output.1), op)?;
        // Check the actual ink and effects even when a smaller output clips them.
        if text_effects::needs_buffer(style) {
            let w = bounds[2] as u32 + margins[0] + margins[2];
            let h = bounds[3] as u32 + margins[1] + margins[3];
            still_codec::buffer_limit(w, h, 12)
                .map_err(|e| still_codec::failure(op, Stage::Render, None, e))?;
        }
        finish(Shaped {
            cache,
            fonts,
            buffer,
            bounds,
            output,
            style,
            margins,
            op,
        })
    })
    .await
    .map_err(|err| io_error(op, Stage::Render, std::io::Error::other(err)))
    .and_then(|result| result)
    .map_err(|err| err.with_local_input_index(index))
}

/// Operation-local glyph geometry. Measurement skips the color and effect buffers.
struct Shaped {
    cache: SwashCache,
    fonts: FontSystem,
    buffer: Buffer,
    bounds: [i32; 4],
    output: (u32, u32),
    style: TextBox<'static>,
    margins: [u32; 4],
    op: &'static str,
}
fn shape(
    text: &str,
    size: u32,
    style: TextBox<'_>,
    width: Option<u32>,
    attrs: &Attrs<'_>,
    fonts: &mut FontSystem,
    op: &'static str,
) -> Result<Option<(Buffer, [i32; 4], SwashCache)>, MediaError> {
    let mut buffer = Buffer::new(
        fonts,
        Metrics::new(size as f32, size as f32 * style.line_spacing),
    );
    let width = width.map(|w| w as f32);
    buffer.set_size(width, None);
    buffer.set_wrap(if width.is_some() {
        Wrap::WordOrGlyph
    } else {
        Wrap::None
    });
    use Anchor::*;
    let align = Some(match style.alignment {
        TopLeft | CenterLeft | BottomLeft => Align::Left,
        TopCenter | Center | BottomCenter => Align::Center,
        _ => Align::Right,
    });
    buffer.set_text(text, attrs, Shaping::Advanced, align);
    buffer.shape_until_scroll(fonts, false);
    if width.is_none() && matches!(align, Some(Align::Center | Align::Right)) {
        let width = buffer
            .layout_runs()
            .map(|run| run.line_w)
            .fold(0.0, f32::max);
        buffer.set_size(Some(width), None);
        buffer.shape_until_scroll(fonts, false);
    }
    let mut cache = SwashCache::new();
    Ok(glyph_bounds(&mut buffer, fonts, &mut cache, style.color, op)?.map(|b| (buffer, b, cache)))
}
fn resolve_font(
    custom: Option<Vec<u8>>,
    style: TextBox<'_>,
    op: &'static str,
) -> Result<(FontSystem, String, fontdb::Weight, fontdb::Style), MediaError> {
    let mut db = fontdb::Database::new();
    match custom {
        Some(bytes) => db.load_font_data(bytes),
        None => {
            db.load_font_source(fontdb::Source::Binary(std::sync::Arc::new(LATIN)));
            db.load_font_source(fontdb::Source::Binary(std::sync::Arc::new(DEVANAGARI)));
            db.set_sans_serif_family("Noto Sans");
        }
    }
    let requested_style = style.style.map(|s| match s {
        FontStyle::Normal => fontdb::Style::Normal,
        FontStyle::Italic => fontdb::Style::Italic,
        FontStyle::Oblique => fontdb::Style::Oblique,
    });
    let faces: Vec<_> = db
        .faces()
        .filter(|face| requested_style.is_none_or(|s| face.style == s))
        .filter_map(|face| {
            Some((
                face.id,
                face.weight,
                face.style,
                face.families.first()?.0.clone(),
            ))
        })
        .collect();
    let mut fonts = FontSystem::new_with_locale_and_db("en-US".into(), db);
    for (id, declared, face_style, family) in faces {
        let weight = style.weight.map_or(declared, fontdb::Weight);
        if weight != declared {
            let Some(font) = fonts.get_font(id, weight) else {
                continue;
            };
            let Some(axis) = font
                .as_swash()
                .variations()
                .find_by_tag(u32::from_be_bytes(*b"wght"))
            else {
                continue;
            };
            if !(axis.min_value()..=axis.max_value()).contains(&f32::from(weight.0)) {
                continue;
            }
        }
        return Ok((fonts, family, weight, face_style));
    }
    Err(invalid(
        op,
        "cannot read the selected font or find the requested weight and style",
    ))
}

fn glyph_bounds(
    buffer: &mut Buffer,
    fonts: &mut FontSystem,
    cache: &mut SwashCache,
    rgba: [u8; 4],
    op: &'static str,
) -> Result<Option<[i32; 4]>, MediaError> {
    for run in buffer.layout_runs() {
        if let Some(glyph) = run.glyphs.iter().find(|glyph| glyph.glyph_id == 0) {
            return Err(invalid(
                op,
                &format!(
                    "font is missing a glyph at bytes {}..{} of line {}",
                    glyph.start,
                    glyph.end,
                    run.line_i + 1
                ),
            ));
        }
        if run.line_w > STILL_EDGE as f32 || run.line_y > STILL_EDGE as f32 {
            return Ok(None);
        }
    }
    let color = Color::rgb(rgba[0], rgba[1], rgba[2]);
    let (mut left, mut top, mut right, mut bottom) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    buffer.draw(fonts, cache, color, |x, y, _, _, pixel| {
        if pixel.a() != 0 {
            left = left.min(x);
            top = top.min(y);
            right = right.max(x);
            bottom = bottom.max(y);
        }
    });
    if left > right {
        return Err(invalid(op, "text has no visible glyphs"));
    }
    Ok(Some([left, top, right - left + 1, bottom - top + 1]))
}
impl Shaped {
    fn paint(mut self) -> Result<RgbaImage, MediaError> {
        self.render(None)
    }
    fn highlighted_glyphs(
        buffer: &Buffer,
        starts: &[usize],
        span: &std::ops::Range<usize>,
        op: &'static str,
        mut visit: impl FnMut(&cosmic_text::LayoutGlyph, f32, bool),
    ) -> Result<(), MediaError> {
        for run in buffer.layout_runs() {
            let line = *starts
                .get(run.line_i)
                .ok_or_else(|| invalid(op, "invalid text line"))?;
            for glyph in run.glyphs {
                let (a, b) = (line + glyph.start, line + glyph.end);
                if [span.start, span.end].iter().any(|&i| i > a && i < b) {
                    return Err(invalid(op, "highlight splits a glyph cluster"));
                }
                visit(glyph, run.line_y, a >= span.start && b <= span.end);
            }
        }
        Ok(())
    }
    fn render(
        &mut self,
        mark: Option<(std::ops::Range<usize>, [u8; 3], &[usize])>,
    ) -> Result<RgbaImage, MediaError> {
        let Self {
            cache,
            buffer,
            fonts,
            ..
        } = self;
        let [left, top, w, h] = self.bounds;
        let (output, style, margins, op) = (self.output, self.style, self.margins, self.op);
        let (w, h) = (w as u32, h as u32);
        let [r, g, b, _] = style.color;
        let color = Color::rgb(r, g, b);
        still_codec::buffer_limit(w, h, 4)
            .map_err(|err| still_codec::failure(op, Stage::Render, None, err))?;
        let mut pixels = RgbaImage::new(w, h);
        let mut ink = |x: i32, y: i32, pixel: Color| {
            if pixel.a() != 0 {
                pixels
                    .get_pixel_mut((x - left) as u32, (y - top) as u32)
                    .blend(&Rgba([pixel.r(), pixel.g(), pixel.b(), pixel.a()]));
            }
        };
        if let Some((span, rgb, starts)) = mark {
            Self::highlighted_glyphs(buffer, starts, &span, op, |glyph, y, selected| {
                let c = if selected {
                    Color::rgb(rgb[0], rgb[1], rgb[2])
                } else {
                    color
                };
                let p = glyph.physical((0., y), 1.);
                cache.with_pixels(fonts, p.cache_key, c, |x, y, pixel| {
                    ink(p.x + x, p.y + y, pixel)
                });
            })?;
        } else {
            buffer.draw(fonts, cache, color, |x, y, _, _, pixel| ink(x, y, pixel));
        }
        let raster = text_effects::apply(pixels, style, margins);
        if raster.dimensions() == output {
            return Ok(raster);
        }
        let (x, y) = style.alignment.position(output, raster.dimensions());
        let mut result = RgbaImage::new(output.0, output.1);
        image::imageops::replace(&mut result, &raster, x, y);
        Ok(result)
    }
}

async fn load_font(
    font: Option<Font<'_>>,
    op: &'static str,
    index: usize,
) -> Result<Option<Vec<u8>>, MediaError> {
    Ok(match font {
        None => None,
        Some(Font::Bytes(bytes)) if bytes.len() <= 32 * 1024 * 1024 => Some(bytes.to_vec()),
        Some(Font::Bytes(_)) => {
            return Err(
                invalid(op, "font exceeds the 32 MiB input limit").with_local_input_index(index)
            );
        }
        Some(Font::File(path)) => {
            use tokio::io::AsyncReadExt;
            let font_error =
                |err| io_error(op, Stage::Validation, err).with_local_input_index(index);
            let file = tokio::fs::File::open(super::client::file(path).map_err(font_error)?)
                .await
                .map_err(font_error)?;
            let mut bytes = Vec::new();
            file.take(32 * 1024 * 1024 + 1)
                .read_to_end(&mut bytes)
                .await
                .map_err(font_error)?;
            if bytes.len() > 32 * 1024 * 1024 {
                return Err(invalid(op, "font exceeds the 32 MiB input limit")
                    .with_local_input_index(index));
            }
            Some(bytes)
        }
    })
}

#[cfg(feature = "ffmpeg")]
pub(super) async fn caption<T: Send + 'static>(
    cue: &super::Cue<'_>,
    style: TextBox<'_>,
    canvas: (u32, u32),
    index: usize,
    mut output: impl FnMut(RgbaImage) -> Result<T, MediaError> + Send + 'static,
) -> Result<Vec<(u32, T)>, MediaError> {
    let marks = cue.highlights.to_vec();
    let starts = line_starts(cue.text);
    let frames = cue.frames.clone();
    let op = "render_video";
    layout(
        cue.text,
        style,
        Some(canvas),
        op,
        index,
        move |mut shape| {
            let mut changes = Vec::new();
            let mut paint = |start, pixels| -> Result<(), MediaError> {
                changes.push((frames.start + start, output(pixels)?));
                Ok(())
            };
            let mut last = 0;
            for m in marks {
                if last < m.frames.start {
                    paint(last, shape.render(None)?)?
                }
                last = m.frames.end;
                paint(
                    m.frames.start,
                    shape.render(Some((m.bytes, m.color, &starts)))?,
                )?;
            }
            if last < frames.end - frames.start {
                paint(last, shape.render(None)?)?
            }
            Ok(changes)
        },
    )
    .await
}

#[cfg(feature = "ffmpeg")]
fn line_starts(text: &str) -> Vec<usize> {
    std::iter::once(0)
        .chain(text.match_indices('\n').map(|(i, _)| i + 1))
        .collect()
}

/// Checks shaping and highlight boundaries without allocating or staging a caption raster.
#[cfg(feature = "ffmpeg")]
pub(super) async fn validate_caption(
    cue: &super::Cue<'_>,
    style: TextBox<'_>,
    canvas: (u32, u32),
    index: usize,
) -> Result<(), MediaError> {
    let starts = line_starts(cue.text);
    let marks = cue.highlights.to_vec();
    let op = "render_video";
    layout(cue.text, style, Some(canvas), op, index, move |shape| {
        for mark in marks {
            Shaped::highlighted_glyphs(&shape.buffer, &starts, &mark.bytes, op, |_, _, _| {})?;
        }
        Ok(())
    })
    .await
}
