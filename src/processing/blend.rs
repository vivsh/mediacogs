use image::{Rgba, RgbaImage};

/// Channel blend applied before source-over alpha compositing in nonlinear SDR RGB.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Blend {
    /// Use the source color.
    #[default]
    Normal,
    /// Multiply source and backdrop channels.
    Multiply,
    /// Multiply the inverses of the channels.
    Screen,
    /// Multiply or screen based on the backdrop channel.
    Overlay,
    /// Add channels and clamp to full intensity.
    Add,
}

impl Blend {
    #[cfg(feature = "ffmpeg")]
    /// FFmpeg takes the backdrop as its first input.
    pub(super) fn filter(self) -> Option<&'static str> {
        match self {
            Self::Normal => None,
            Self::Multiply => Some("all_mode=multiply"),
            Self::Screen => Some("all_mode=screen"),
            Self::Overlay => Some("all_mode=overlay"),
            Self::Add => Some("all_mode=addition"),
        }
    }

    fn mix(self, b: f32, s: f32) -> f32 {
        match self {
            Self::Normal => s,
            Self::Multiply => b * s,
            Self::Screen => 1.0 - (1.0 - b) * (1.0 - s),
            Self::Overlay if b < 0.5 => 2.0 * b * s,
            Self::Overlay => 1.0 - 2.0 * (1.0 - b) * (1.0 - s),
            Self::Add => (b + s).min(1.0),
        }
    }
}

fn pixel(mode: Blend, back: Rgba<u8>, src: Rgba<u8>) -> Rgba<u8> {
    let [b0, b1, b2, b] = back.0.map(|v| f32::from(v) / 255.0);
    let [s0, s1, s2, a] = src.0.map(|v| f32::from(v) / 255.0);
    let alpha = a + (1.0 - a) * b;
    let byte = |v: f32| (255.0 * v).round() as u8;
    if alpha == 0.0 {
        return Rgba([0; 4]);
    }
    let channel =
        |bg, fg| byte((a * ((1.0 - b) * fg + b * mode.mix(bg, fg)) + (1.0 - a) * b * bg) / alpha);
    Rgba([
        channel(b0, s0),
        channel(b1, s1),
        channel(b2, s2),
        byte(alpha),
    ])
}

pub(super) fn composite(mode: Blend, base: &mut RgbaImage, layer: &RgbaImage, x: i64, y: i64) {
    let end_x = (x + i64::from(layer.width())).min(i64::from(base.width()));
    let end_y = (y + i64::from(layer.height())).min(i64::from(base.height()));
    for j in y.max(0)..end_y {
        for i in x.max(0)..end_x {
            let src = layer[((i - x) as u32, (j - y) as u32)];
            if src[3] > 0 {
                let dst = base.get_pixel_mut(i as u32, j as u32);
                *dst = pixel(mode, *dst, src);
            }
        }
    }
}

#[cfg(test)]
#[path = "tests/blend.rs"]
mod tests;
