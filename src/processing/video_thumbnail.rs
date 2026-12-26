use super::{
    Execute, ImageEncoding, ImageOutput, MediaProcessor, Request, Stage, Tool,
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
    pub(super) input: &'a Path,
    /// New image file or buffer to replace after verification.
    pub(super) output: ImageOutput<'a>,
    /// Maximum output width, from 1 through 4096.
    pub(super) max_width: u32,
    /// Maximum output height, from 1 through 4096.
    pub(super) max_height: u32,
    /// Time since the first displayed picture. The picture end is exclusive.
    pub(super) timestamp: Duration,
    /// Output codec, independent of the destination filename.
    pub(super) encoding: ImageEncoding,
}
impl<'a> VideoThumbnail<'a> {
    /// Returns the requested input.
    pub fn input(&self) -> &'a Path {
        self.input
    }
    /// Returns the requested output.
    pub fn output(&self) -> &ImageOutput<'a> {
        &self.output
    }
    #[cfg(feature = "testing")]
    pub(crate) fn into_output(self) -> ImageOutput<'a> {
        self.output
    }
    /// Returns the requested max width.
    pub fn max_width(&self) -> u32 {
        self.max_width
    }
    /// Returns the requested max height.
    pub fn max_height(&self) -> u32 {
        self.max_height
    }
    /// Returns the requested timestamp.
    pub fn get_timestamp(&self) -> Duration {
        self.timestamp
    }
    /// Returns the requested encoding.
    pub fn get_encoding(&self) -> ImageEncoding {
        self.encoding
    }

    /// Builds a PNG thumbnail request for the first displayed picture.
    pub fn new(
        input: &'a Path,
        max_width: u32,
        max_height: u32,
        output: impl Into<ImageOutput<'a>>,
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
    #[must_use]
    pub fn timestamp(mut self, timestamp: Duration) -> Self {
        self.timestamp = timestamp;
        self
    }
    /// Selects PNG, JPEG with a quality setting, or lossless WebP.
    #[must_use]
    pub fn encoding(mut self, encoding: ImageEncoding) -> Self {
        self.encoding = encoding;
        self
    }
}
impl private::Sealed for VideoThumbnail<'_> {}
impl Request for VideoThumbnail<'_> {
    type Output = ();
    const OPERATION: &'static str = "video_thumbnail";
}
impl Execute<VideoThumbnail<'_>> for MediaProcessor {
    async fn execute(&self, req: VideoThumbnail<'_>) -> Result<(), MediaError> {
        async { video(self, req).await }
            .await
            .map_err(MediaError::before_publication)
    }
}

/// Decode one displayed frame to private scratch space, release it, then publish the verified thumbnail.
async fn video(r: &impl Runner, req: VideoThumbnail<'_>) -> Result<(), MediaError> {
    const OP: &str = VideoThumbnail::OPERATION;
    let bounds = validate(OP, req.max_width, req.max_height, req.encoding)?;
    let index = if req.timestamp.is_zero() {
        0
    } else {
        probe::frame_at(r, OP, req.input, req.timestamp).await?
    };
    let (pixels, sar) = tools::staged(
        OP,
        None,
        Stage::Render,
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
            r.run(OP, Stage::Render, Tool::Ffmpeg, cmd, 0).await?;
            still_codec::decode(
                OP,
                Stage::Verification,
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
