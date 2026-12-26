//! Alpha coverage for fitted images and moving layers.
#[cfg(feature = "ffmpeg")]
use super::image::invalid;
use super::{ImageInput, Layer, Stage, still_codec};
use crate::MediaError;
use image::RgbaImage;
#[cfg(feature = "ffmpeg")]
use std::path::Path;
/// Single coverage channel. Luminance uses full-range Rec. 709 weights.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum MaskChannel {
    /// Require explicit source alpha.
    Alpha,
    /// White reveals and black hides the layer.
    Luminance,
}
/// Per-pixel coverage multiplied by the existing alpha before compositing.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
pub enum Mask<'a> {
    /// A stretched still mask.
    Image {
        /// Local encoded image.
        input: ImageInput<'a>,
        /// Requested coverage.
        channel: MaskChannel,
    },
    /// A moving mask at the output cadence.
    #[cfg(feature = "ffmpeg")]
    Video {
        /// Local path.
        path: &'a Path,
        /// Source offset at the output cadence.
        offset_frames: u32,
        /// Requested coverage.
        channel: MaskChannel,
    },
    /// Key on Euclidean RGB distance, normalized to the unit interval.
    ChromaKey {
        /// Fully transparent color.
        color: [u8; 3],
        /// Radius of the fully transparent region.
        similarity: f32,
        /// Linear falloff beyond the radius.
        softness: f32,
    },
}
impl<'a> Layer<'a> {
    /// Apply one mask to the fitted layer before blending.
    #[must_use]
    pub fn mask(mut self, mask: Mask<'a>) -> Self {
        self.mask = Some(mask);
        self
    }
}
pub(super) async fn apply(
    mut pixels: RgbaImage,
    mask: Mask<'_>,
    op: &'static str,
    i: usize,
) -> Result<RgbaImage, MediaError> {
    let (w, h) = pixels.dimensions();
    let decoded = match mask {
        Mask::Image { input, channel } => Some((
            still_codec::mask(op, i, input, channel == MaskChannel::Alpha).await?,
            channel,
        )),
        #[cfg(feature = "ffmpeg")]
        Mask::Video { .. } => {
            return Err(
                invalid(op, "video masks require a moving timeline").with_local_input_index(i)
            );
        }
        Mask::ChromaKey { .. } => None,
    };
    let key = match mask {
        Mask::ChromaKey {
            color,
            similarity,
            softness,
        } => Some((color, similarity, softness)),
        _ => None,
    };
    still_codec::blocking(op, Stage::Render, Some(i), move || {
        if let Some((source, channel)) = decoded {
            let gray = image::GrayImage::from_fn(source.width(), source.height(), |x, y| {
                let [r, g, b, a] = source[(x, y)].0;
                image::Luma([match channel {
                    MaskChannel::Alpha => a,
                    MaskChannel::Luminance => {
                        (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32).round() as u8
                    }
                }])
            });
            still_codec::buffer_limit(w, gray.height(), 4)?;
            let gray = image::imageops::resize(&gray, w, h, image::imageops::FilterType::Triangle);
            for (p, m) in pixels.pixels_mut().zip(gray.pixels()) {
                p[3] = ((p[3] as u16 * m[0] as u16 + 127) / 255) as u8
            }
        } else if let Some((color, s, t)) = key {
            for p in pixels.pixels_mut() {
                let d = color
                    .iter()
                    .zip(&p.0)
                    .map(|(&a, &b)| (a as f32 - b as f32).powi(2))
                    .sum::<f32>()
                    .sqrt()
                    / 441.67294;
                let k = if t == 0. {
                    f32::from(d > s)
                } else {
                    ((d - s) / t).clamp(0., 1.)
                };
                p[3] = (p[3] as f32 * k).round() as u8
            }
        }
        Ok(pixels)
    })
    .await
}
