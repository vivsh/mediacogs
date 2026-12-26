use super::{client::private, image::invalid, still_codec, *};
use crate::MediaError;
/// Mean absolute channel differences between two equally sized rasters, in 0–255 units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameDifference {
    /// Red channel.
    pub red: f64,
    /// Green channel.
    pub green: f64,
    /// Blue channel.
    pub blue: f64,
    /// Alpha channel.
    pub alpha: f64,
}
/// Compare equal-size oriented images. Returns mean absolute RGBA errors in 0..=255.
#[derive(Clone, Copy, Debug)]
pub struct CompareFrames<'a> {
    /// First image.
    pub(super) left: ImageInput<'a>,
    /// Second image.
    pub(super) right: ImageInput<'a>,
}
impl<'a> CompareFrames<'a> {
    /// Returns the requested left.
    pub fn left(&self) -> ImageInput<'a> {
        self.left
    }
    /// Returns the requested right.
    pub fn right(&self) -> ImageInput<'a> {
        self.right
    }

    /// Compare encoded files or buffers without resizing.
    pub fn new(left: impl Into<ImageInput<'a>>, right: impl Into<ImageInput<'a>>) -> Self {
        Self {
            left: left.into(),
            right: right.into(),
        }
    }
    async fn compare(
        self,
        #[cfg(feature = "ffmpeg")] processor: Option<&MediaProcessor>,
    ) -> Result<FrameDifference, MediaError> {
        let op = CompareFrames::OPERATION;
        let a = still::decode_source(
            #[cfg(feature = "ffmpeg")]
            processor,
            self.left,
            0,
            op,
        )
        .await?;
        let b = still::decode_source(
            #[cfg(feature = "ffmpeg")]
            processor,
            self.right,
            1,
            op,
        )
        .await?;
        if a.dimensions() != b.dimensions() {
            return Err(invalid(op, "comparison requires equal dimensions"));
        }
        still_codec::blocking(op, Stage::Probe, None, move || {
            let mut sum = [0u64; 4];
            for (x, y) in a.pixels().zip(b.pixels()) {
                for i in 0..4 {
                    sum[i] += x[i].abs_diff(y[i]) as u64
                }
            }
            let [red, green, blue, alpha] = sum.map(|n| n as f64 / (a.len() / 4) as f64);
            Ok(FrameDifference {
                red,
                green,
                blue,
                alpha,
            })
        })
        .await
    }
}
impl private::Sealed for CompareFrames<'_> {}
impl Request for CompareFrames<'_> {
    type Output = FrameDifference;
    const OPERATION: &'static str = "compare_frames";
}
impl Execute<CompareFrames<'_>> for ImageProcessor {
    async fn execute(&self, r: CompareFrames<'_>) -> Result<FrameDifference, MediaError> {
        r.compare(
            #[cfg(feature = "ffmpeg")]
            None,
        )
        .await
    }
}
#[cfg(feature = "ffmpeg")]
impl Execute<CompareFrames<'_>> for MediaProcessor {
    async fn execute(&self, r: CompareFrames<'_>) -> Result<FrameDifference, MediaError> {
        r.compare(Some(self)).await
    }
}
