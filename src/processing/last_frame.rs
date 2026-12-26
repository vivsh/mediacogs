use super::{
    Execute, MediaProcessor, Request,
    client::private,
    diagnostic::*,
    tools::{self, Runner},
};
use crate::MediaError;
use std::path::Path;
/// Extracts the final displayed frame of the primary video stream into a new RGB PNG.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct ExtractLastFrame<'a> {
    /// Seekable local clip.
    pub(super) input: &'a Path,
    /// New destination. Existing files are preserved.
    pub(super) output: &'a Path,
}
impl<'a> ExtractLastFrame<'a> {
    /// Returns the requested input.
    pub fn input(&self) -> &'a Path {
        self.input
    }
    /// Returns the requested output.
    pub fn output(&self) -> &'a Path {
        self.output
    }

    /// Constructs a request borrowing both paths through completion.
    pub fn new(input: &'a Path, output: &'a Path) -> Self {
        Self { input, output }
    }
}
impl private::Sealed for ExtractLastFrame<'_> {}
impl Request for ExtractLastFrame<'_> {
    type Output = ();
    const OPERATION: &'static str = "extract_last_frame";
}
impl Execute<ExtractLastFrame<'_>> for MediaProcessor {
    async fn execute(&self, req: ExtractLastFrame<'_>) -> Result<(), MediaError> {
        extract(self, req)
            .await
            .map_err(MediaError::before_publication)
    }
}

/// Decode through EOF and check that the produced PNG can be decoded before publication.
async fn extract(r: &impl Runner, req: ExtractLastFrame<'_>) -> Result<(), MediaError> {
    const OP: &str = ExtractLastFrame::OPERATION;
    tools::render(OP, req.output, async |path| {
        let mut cmd = tools::command(Tool::Ffmpeg);
        cmd.args(["-err_detect", "explode"]);
        tools::input(&mut cmd, tools::VIDEO, req.input, OP)?;
        // A single framecrc record reports the geometry negotiated by FFmpeg's display transform.
        // The independent PNG output keeps consuming frames through EOF.
        cmd.args([
            "-map",
            "0:V:0",
            "-frames:v",
            "1",
            "-c:v",
            "wrapped_avframe",
            "-f",
            "framecrc",
            "pipe:1",
        ]);
        cmd.args([
            "-map",
            "0:V:0",
            "-fps_mode",
            "passthrough",
            "-pix_fmt",
            "rgb24",
            "-c:v",
            "png",
            "-f",
            "image2",
            "-update",
            "1",
        ])
        .arg(path);
        let record = r.run(OP, Stage::Render, Tool::Ffmpeg, cmd, 4096).await?;
        let expected = displayed_dimensions(&record).ok_or_else(|| {
            Diagnostic::new(Stage::Verification, Issue::MalformedProbe)
                .error(OP, "FFmpeg did not report the displayed frame dimensions")
        })?;
        super::still_codec::verify_file(OP, path, ::image::ImageFormat::Png, expected).await
    })
    .await
}

/// Read the sole video stream's displayed width and height from a framecrc header.
fn displayed_dimensions(report: &[u8]) -> Option<(u32, u32)> {
    let value = std::str::from_utf8(report)
        .ok()?
        .lines()
        .find_map(|line| line.strip_prefix("#dimensions 0:"))?;
    let (w, h) = value.trim().split_once('x')?;
    let (w, h) = (w.parse().ok()?, h.parse().ok()?);
    (w > 0 && h > 0).then_some((w, h))
}

#[cfg(test)]
#[path = "tests/last_frame.rs"]
mod tests;
