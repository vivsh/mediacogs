use super::{client::private, image::invalid, still_codec, *};
use crate::MediaError;
/// Compare equal-size oriented images. Returns mean absolute RGBA errors in 0..=255.
#[derive(Clone, Copy, Debug)]
pub struct CompareFrames<'a> {
    /// First image.
    pub left: ImageInput<'a>,
    /// Second image.
    pub right: ImageInput<'a>,
}
impl<'a> CompareFrames<'a> {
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
    ) -> Result<[f64; 4], MediaError> {
        let op = "compare_frames";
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
        still_codec::blocking(op, LocalStage::Probe, None, move || {
            let mut sum = [0u64; 4];
            for (x, y) in a.pixels().zip(b.pixels()) {
                for i in 0..4 {
                    sum[i] += x[i].abs_diff(y[i]) as u64
                }
            }
            Ok(sum.map(|n| n as f64 / (a.len() / 4) as f64))
        })
        .await
    }
}
impl private::Sealed for CompareFrames<'_> {}
impl LocalRequest for CompareFrames<'_> {
    type Output = [f64; 4];
}
impl ExecuteLocal<CompareFrames<'_>> for ImageProcessor {
    async fn execute(&self, r: CompareFrames<'_>) -> Result<[f64; 4], MediaError> {
        r.compare(
            #[cfg(feature = "ffmpeg")]
            None,
        )
        .await
    }
}
#[cfg(feature = "ffmpeg")]
impl ExecuteLocal<CompareFrames<'_>> for MediaProcessor {
    async fn execute(&self, r: CompareFrames<'_>) -> Result<[f64; 4], MediaError> {
        r.compare(Some(self)).await
    }
}
