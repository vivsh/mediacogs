//! Raster effects around the shaped glyph image.
use super::{TextBox, blend, image::invalid};
use crate::MediaError;
use image::{GrayImage, Luma, Rgba, RgbaImage, imageops};
use std::collections::VecDeque;

/// Left, top, right and bottom extents beyond the ink.
pub(super) fn margins(style: TextBox<'_>, op: &'static str) -> Result<[u32; 4], MediaError> {
    let (outline, shadow) = (style.outline, style.shadow);
    let edge = i64::from(outline.map_or(0, |o| o.width));
    let (dx, dy, blur) = shadow.map_or((0, 0, 0), |s| {
        (
            i64::from(s.offset.0),
            i64::from(s.offset.1),
            i64::from(s.blur),
        )
    });
    if edge > 32 || blur > 32 {
        return Err(invalid(
            op,
            "outline width and shadow blur must be at most 32 pixels",
        ));
    }
    let (px, py) = (i64::from(style.padding.0), i64::from(style.padding.1));
    let bleed = blur * 3;
    let margins = [
        edge.max(bleed - dx) + px,
        edge.max(bleed - dy) + py,
        edge.max(bleed + dx) + px,
        edge.max(bleed + dy) + py,
    ];
    if margins
        .iter()
        .any(|&m| m > i64::from(super::image::STILL_EDGE))
    {
        return Err(invalid(op, "text margins exceed 8192 pixels"));
    }
    Ok(margins.map(|m| m as u32))
}
pub(super) fn needs_buffer(style: TextBox<'_>) -> bool {
    style.outline.is_some() || style.shadow.is_some() || style.padding != (0, 0)
}

pub(super) fn apply(
    mut glyphs: RgbaImage,
    style: TextBox<'_>,
    [x, y, right, bottom]: [u32; 4],
) -> RgbaImage {
    let (outline, shadow) = (style.outline, style.shadow);
    if !needs_buffer(style) {
        apply_fill_opacity(&mut glyphs, style.color[3]);
        return glyphs;
    }
    let (w, h) = (glyphs.width() + x + right, glyphs.height() + y + bottom);
    let mut out = RgbaImage::new(w, h);
    if let Some(shadow) = shadow {
        let (dx, dy) = (i64::from(shadow.offset.0), i64::from(shadow.offset.1));
        let mut alpha = GrayImage::new(w, h);
        fill_alpha(
            &mut alpha,
            &glyphs,
            (i64::from(x) + dx) as u32,
            (i64::from(y) + dy) as u32,
        );
        if shadow.blur != 0 {
            alpha = imageops::blur(&alpha, shadow.blur as f32);
        }
        paint(&mut out, &alpha, shadow.color);
    }
    if let Some(outline) = outline.filter(|o| o.width != 0) {
        let mut alpha = GrayImage::new(w, h);
        fill_alpha(&mut alpha, &glyphs, x, y);
        let alpha = dilate(&dilate(&alpha, outline.width, false), outline.width, true);
        paint(&mut out, &alpha, outline.color);
    }
    apply_fill_opacity(&mut glyphs, style.color[3]);
    blend::composite(
        super::Blend::Normal,
        &mut out,
        &glyphs,
        i64::from(x),
        i64::from(y),
    );
    out
}

fn apply_fill_opacity(glyphs: &mut RgbaImage, opacity: u8) {
    if opacity != 255 {
        for pixel in glyphs.pixels_mut() {
            pixel[3] = ((u16::from(pixel[3]) * u16::from(opacity) + 127) / 255) as u8;
        }
    }
}

fn fill_alpha(dst: &mut GrayImage, src: &RgbaImage, x: u32, y: u32) {
    for (i, j, pixel) in src.enumerate_pixels() {
        dst.put_pixel(x + i, y + j, Luma([pixel[3]]));
    }
}

fn paint(dst: &mut RgbaImage, mask: &GrayImage, color: [u8; 4]) {
    let layer = RgbaImage::from_fn(mask.width(), mask.height(), |x, y| {
        let mut pixel = color;
        pixel[3] = ((u16::from(color[3]) * u16::from(mask[(x, y)][0]) + 127) / 255) as u8;
        Rgba(pixel)
    });
    blend::composite(super::Blend::Normal, dst, &layer, 0, 0);
}

/// Sliding max along one axis, with work linear in the number of mask pixels.
fn dilate(src: &GrayImage, radius: u32, vertical: bool) -> GrayImage {
    let (w, h) = src.dimensions();
    let (rows, cols) = if vertical { (w, h) } else { (h, w) };
    let point = |row, col| if vertical { (row, col) } else { (col, row) };
    let mut result = GrayImage::new(w, h);
    let mut values: VecDeque<(u32, u8)> = VecDeque::new();
    for row in 0..rows {
        values.clear();
        let mut next = 0;
        for col in 0..cols {
            while next < cols && next <= col + radius {
                let value = src[point(row, next)][0];
                while values.back().is_some_and(|&(_, p)| p <= value) {
                    values.pop_back();
                }
                values.push_back((next, value));
                next += 1;
            }
            while values.front().is_some_and(|&(i, _)| i + radius < col) {
                values.pop_front();
            }
            result[point(row, col)] = Luma([values.front().map_or(0, |&(_, v)| v)]);
        }
    }
    result
}
