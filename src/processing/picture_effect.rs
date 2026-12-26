use super::{Rect, diagnostic::*, image::invalid, render_video::OP, still};
use crate::{Canvas, MediaError};
use std::path::Path;
/// Final picture operations in insertion order.
#[non_exhaustive]
#[derive(Debug, Clone, Copy)]
pub enum Effect<'a> {
    /// Fade from black.
    FadeIn {
        /// Positive frame count.
        frames: u32,
    },
    /// Fade to black.
    FadeOut {
        /// Positive frame count.
        frames: u32,
    },
    /// Desaturate the processed area.
    Grayscale,
    /// Gaussian blur.
    Blur {
        /// Standard deviation from 1 to 256.
        radius: u32,
    },
    /// Average square blocks.
    Pixelate {
        /// Block side from 1 to 1024.
        block: u32,
    },
    /// Add a luma offset.
    Brightness {
        /// Signed unit interval.
        delta: f32,
    },
    /// Adjust contrast about mid-gray.
    Contrast {
        /// Factor from 0 to 4.
        factor: f32,
    },
    /// Scale colour saturation.
    Saturation {
        /// Factor from 0 to 3.
        factor: f32,
    },
    /// Apply a gamma curve.
    Gamma {
        /// Exponent parameter from 0.1 to 10.
        value: f32,
    },
    /// Darken outer edges.
    Vignette {
        /// Unit interval.
        strength: f32,
    },
    /// Apply a local 3D Cube table, bounded to 8 MiB.
    Lut {
        /// Local Cube file.
        path: &'a Path,
    },
}
/// Reject effect controls that cannot be repaired by resolving the timeline.
pub(super) fn validate(
    effects: &[(Option<Rect>, Effect<'_>)],
    canvas: Option<(u32, u32)>,
    limit: Option<u64>,
) -> Result<(), MediaError> {
    use crate::error::InputLocation;
    use Effect::*;
    for (index, &(rect, effect)) in effects.iter().enumerate() {
        let locate = |error: MediaError| error.at_input(InputLocation::Effect(index));
        let valid = match effect {
            FadeIn { frames } | FadeOut { frames } => {
                frames > 0 && limit.is_none_or(|length| u64::from(frames) <= length)
            }
            Blur { radius } => (1..=256).contains(&radius),
            Pixelate { block } => (1..=1024).contains(&block),
            Brightness { delta } => (-1.0..=1.).contains(&delta),
            Contrast { factor } => (0.0..=4.).contains(&factor),
            Saturation { factor } => (0.0..=3.).contains(&factor),
            Gamma { value } => (0.1..=10.).contains(&value),
            Vignette { strength } => (0.0..=1.).contains(&strength),
            Grayscale | Lut { .. } => true,
        };
        if !valid {
            return Err(locate(invalid(OP, "invalid picture effect controls")));
        }
        if let Some(rect) = rect {
            still::checked_crop(OP, &rect, canvas.unwrap_or((u32::MAX, u32::MAX)))
                .map_err(locate)?;
        }
    }
    Ok(())
}
impl Effect<'_> {
    async fn filter(&self, total: u64, output: &Path, i: usize) -> Result<String, MediaError> {
        use Effect::*;
        Ok(match *self {
            FadeIn { frames } | FadeOut { frames } => {
                let (direction, start) = match *self {
                    FadeIn { .. } => ("in", 0),
                    FadeOut { frames: 1 } if total == 1 => ("in", 0),
                    FadeOut { frames: 1 } => ("out", total - 2),
                    _ => ("out", total - u64::from(frames)),
                };
                let n = frames.saturating_sub(1).max(1);
                format!("fade=t={direction}:s={start}:n={n}:color=black")
            }
            Grayscale => "hue=s=0".into(),
            Blur { radius } => format!("gblur=sigma={radius}"),
            Pixelate { block } => {
                format!("pixelize=w={block}:h={block}")
            }
            Brightness { delta } => {
                format!("eq=brightness={delta}")
            }
            Contrast { factor } => format!("eq=contrast={factor}"),
            Saturation { factor } => {
                format!("eq=saturation={factor}")
            }
            Gamma { value } => format!("eq=gamma={value}"),
            Vignette { strength } => {
                format!("vignette=angle=PI/2*{strength}")
            }
            Lut { path } => {
                use tokio::io::AsyncReadExt;
                let io = |e| io_error(OP, Stage::Validation, e);
                let file = tokio::fs::File::open(path).await.map_err(io)?;
                if !file.metadata().await.map_err(io)?.is_file() {
                    return Err(invalid(OP, "expected a regular Cube file"));
                }
                let mut bytes = Vec::new();
                file.take(8388609)
                    .read_to_end(&mut bytes)
                    .await
                    .map_err(io)?;
                if bytes.len() > 8388608 || !bytes.is_ascii() || bytes.contains(&0) {
                    return Err(invalid(OP, "invalid or excessive Cube table"));
                }
                let name = format!("grade-{i}.cube");
                tokio::fs::write(output.with_file_name(&name), bytes)
                    .await
                    .map_err(io)?;
                format!("lut3d=file={name}")
            }
        })
    }
}
pub(super) async fn append(
    g: &mut String,
    picture: &str,
    total: u64,
    canvas: Canvas,
    effects: &[(Option<Rect>, Effect<'_>)],
    output: &Path,
) -> Result<(), MediaError> {
    g.push_str(&format!(";[{picture}]"));
    for (i, (rect, fx)) in effects.iter().enumerate() {
        let locate = |e: MediaError| e.at_input(crate::error::InputLocation::Effect(i));
        let filter = fx.filter(total, output, i).await.map_err(locate)?;
        if let Some(r) = rect {
            still::checked_crop(OP, r, (canvas.width, canvas.height)).map_err(locate)?;
            let Rect {
                x,
                y,
                width,
                height,
            } = *r;
            g.push_str(&format!("format=yuv444p,split[bgfx{i}][infx{i}];[infx{i}]crop={width}:{height}:{x}:{y}:exact=1,{filter}[patchfx{i}];[bgfx{i}][patchfx{i}]overlay={x}:{y}:format=yuv444,"))
        } else {
            g.push_str(&filter);
            g.push(',')
        }
    }
    g.push_str("format=yuv420p[v]");
    Ok(())
}
