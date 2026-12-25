use super::{
    ExecuteLocal, ImageEncoding, ImageOutput, LocalRequest, LocalStage, MediaProcessor, Tool,
    client::private,
    probe, still_codec,
    thumbnail::{thumbnail, validate},
    tools::{self, Runner},
};
use crate::MediaError;
use std::{path::Path, time::Duration};
/// Makes a thumbnail from the primary video picture, in display orientation.
#[derive(Debug)]
#[non_exhaustive]
pub struct VideoThumbnail<'a> {
    /// Local, seekable video file.
    pub input: &'a Path,
    /// New image file or buffer to replace after verification.
    pub output: ImageOutput<'a>,
    /// Maximum output width, from 1 through 4096.
    pub max_width: u32,
    /// Maximum output height, from 1 through 4096.
    pub max_height: u32,
    /// Time since the first displayed picture. The picture end is exclusive.
    pub timestamp: Duration,
    /// Output codec, independent of the destination filename.
    pub encoding: ImageEncoding,
}
impl<'a> VideoThumbnail<'a> {
    /// Builds a PNG thumbnail request for the first displayed picture.
    pub fn new(
        input: &'a Path,
        output: impl Into<ImageOutput<'a>>,
        max_width: u32,
        max_height: u32,
    ) -> Self {
        Self {
            input,
            output: output.into(),
            max_width,
            max_height,
            timestamp: Duration::ZERO,
            encoding: ImageEncoding::Png,
        }
    }
    /// Selects the frame on screen at this playback time. An out-of-range time fails execution.
    pub fn with_timestamp(mut self, timestamp: Duration) -> Self {
        self.timestamp = timestamp;
        self
    }
    /// Selects PNG, JPEG with a quality setting, or lossless WebP.
    pub fn with_encoding(mut self, encoding: ImageEncoding) -> Self {
        self.encoding = encoding;
        self
    }
}
impl private::Sealed for VideoThumbnail<'_> {}
impl LocalRequest for VideoThumbnail<'_> {
    type Output = ();
}
impl ExecuteLocal<VideoThumbnail<'_>> for MediaProcessor {
    async fn execute(&self, req: VideoThumbnail<'_>) -> Result<(), MediaError> {
        video(self, req).await
    }
}

/// Decode one displayed frame to private scratch space, release it, then publish the verified thumbnail.
async fn video(r: &impl Runner, req: VideoThumbnail<'_>) -> Result<(), MediaError> {
    const OP: &str = "video_thumbnail";
    let bounds = validate(OP, req.max_width, req.max_height, req.encoding)?;
    let index = if req.timestamp.is_zero() {
        0
    } else {
        probe::frame_at(r, OP, req.input, req.timestamp).await?
    };
    let (pixels, sar) = tools::staged(
        OP,
        None,
        LocalStage::Render,
        "Thumbnail frame decoded",
        async |dir| {
            let path = dir.join("picture");
            let mut cmd = tools::command(Tool::Ffmpeg);
            cmd.args(["-err_detect", "explode"]);
            tools::input(&mut cmd, tools::VIDEO, req.input, OP)?;
            cmd.args(["-map", "0:V:0", "-vf"])
                .arg(format!("trim=start_frame={index}"))
                .args([
                    "-frames:v",
                    "1",
                    "-fps_mode",
                    "passthrough",
                    "-pix_fmt",
                    "rgba",
                    "-c:v",
                    "png",
                    "-f",
                    "image2",
                    "-update",
                    "1",
                ])
                .arg(&path);
            r.run(OP, LocalStage::Render, Tool::Ffmpeg, cmd, 0).await?;
            still_codec::decode(
                OP,
                LocalStage::Verification,
                0,
                path.as_path().into(),
                Some(image::ImageFormat::Png),
            )
            .await
        },
    )
    .await?;
    thumbnail(OP, pixels, sar, bounds, req.encoding, req.output).await
}
