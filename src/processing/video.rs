use super::{
    Execute, MediaProcessor, Request,
    client::private,
    diagnostic::*,
    image::{Fit, Framing, contain_scale, invalid, size},
    probe::{self, AudioDuration, MeasurePictureTiming, MediaProfile},
    tools::{self, Runner},
};
use crate::{Canvas, MediaError};
use std::process::Command;
use std::{path::Path, time::Duration};
/// Policy when replacement audio exceeds the decoded picture duration.
#[derive(Clone, Copy, Debug)]
pub enum AudioOverrun {
    /// Reject an overrun larger than one microsecond.
    Reject,
}
/// Audio attached to a copied video stream.
#[derive(Clone, Copy, Debug)]
pub enum AudioMux<'a> {
    /// Drop all audio streams.
    Remove,
    /// Pad short replacement audio to picture length.
    Replace {
        /// Local audio source.
        input: &'a Path,
        /// Policy for an audio stream longer than the picture.
        overrun: AudioOverrun,
    },
}
/// Retains a time-capped prefix at original cadence.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct TrimVideo<'a> {
    /// Source clip.
    pub(super) input: &'a Path,
    /// New MP4 destination.
    pub(super) output: &'a Path,
    /// Positive elapsed time cap.
    pub(super) limit: Duration,
    /// Optional output framing.
    pub(super) fit: Option<Fit>,
}
impl<'a> TrimVideo<'a> {
    /// Returns the requested input.
    pub fn input(&self) -> &'a Path {
        self.input
    }
    /// Returns the requested output.
    pub fn output(&self) -> &'a Path {
        self.output
    }
    /// Returns the requested limit.
    pub fn limit(&self) -> Duration {
        self.limit
    }
    /// Returns the requested fit.
    pub fn get_fit(&self) -> Option<Fit> {
        self.fit
    }

    /// Constructs the required inputs for TrimVideo.
    pub fn new(input: &'a Path, limit: Duration, output: &'a Path) -> Self {
        Self {
            input,
            output,
            limit,
            fit: None,
        }
    }
    /// Optional output framing.
    #[must_use]
    pub fn fit(mut self, value: Fit) -> Self {
        self.fit = Some(value);
        self
    }
}
impl private::Sealed for TrimVideo<'_> {}
impl Request for TrimVideo<'_> {
    type Output = ();
    const OPERATION: &'static str = "trim_video";
}
impl Execute<TrimVideo<'_>> for MediaProcessor {
    async fn execute(&self, req: TrimVideo<'_>) -> Result<(), MediaError> {
        trim(self, req)
            .await
            .map_err(MediaError::before_publication)
    }
}
/// Produces exactly the requested count of silent frames.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct TrimVideoFrames<'a> {
    /// Source clip.
    pub(super) input: &'a Path,
    /// New MP4 destination.
    pub(super) output: &'a Path,
    /// Exact number of frames.
    pub(super) frames: u32,
    /// Playback frames per second.
    pub(super) fps: u32,
    /// Optional exact output canvas. Center-pad the native raster without rescaling.
    pub(super) padding: Option<Canvas>,
    /// Accepted encoded source rasters, when restricted by the caller.
    pub(super) allowed_input_sizes: Option<&'a [Canvas]>,
}
impl<'a> TrimVideoFrames<'a> {
    /// Returns the requested input.
    pub fn input(&self) -> &'a Path {
        self.input
    }
    /// Returns the requested output.
    pub fn output(&self) -> &'a Path {
        self.output
    }
    /// Returns the requested frames.
    pub fn frames(&self) -> u32 {
        self.frames
    }
    /// Returns the requested fps.
    pub fn fps(&self) -> u32 {
        self.fps
    }
    /// Returns the requested padding.
    pub fn get_padding(&self) -> Option<Canvas> {
        self.padding
    }
    /// Returns the requested allowed input sizes.
    pub fn get_allowed_input_sizes(&self) -> Option<&'a [Canvas]> {
        self.allowed_input_sizes
    }

    /// Constructs the required inputs for TrimVideoFrames.
    pub fn new(input: &'a Path, frames: u32, fps: u32, output: &'a Path) -> Self {
        Self {
            input,
            output,
            frames,
            fps,
            padding: None,
            allowed_input_sizes: None,
        }
    }
    /// Centers the native picture on a black canvas. A smaller canvas fails validation.
    #[must_use]
    pub fn padding(mut self, canvas: Canvas) -> Self {
        self.padding = Some(canvas);
        self
    }
    /// Requires the primary picture to match one of the listed exact input sizes.
    #[must_use]
    pub fn allowed_input_sizes(mut self, sizes: &'a [Canvas]) -> Self {
        self.allowed_input_sizes = Some(sizes);
        self
    }
}
impl private::Sealed for TrimVideoFrames<'_> {}
impl Request for TrimVideoFrames<'_> {
    type Output = ();
    const OPERATION: &'static str = "trim_video_frames";
}
impl Execute<TrimVideoFrames<'_>> for MediaProcessor {
    async fn execute(&self, req: TrimVideoFrames<'_>) -> Result<(), MediaError> {
        trim_frames(self, req)
            .await
            .map_err(MediaError::before_publication)
    }
}
/// Remuxes primary encoded picture without re-encoding.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct CopyVideoStream<'a> {
    /// Source clip.
    pub(super) input: &'a Path,
    /// New MP4 destination.
    pub(super) output: &'a Path,
    /// Audio removal or replacement policy.
    pub(super) audio: AudioMux<'a>,
}
impl<'a> CopyVideoStream<'a> {
    /// Returns the requested input.
    pub fn input(&self) -> &'a Path {
        self.input
    }
    /// Returns the requested output.
    pub fn output(&self) -> &'a Path {
        self.output
    }
    /// Returns the requested audio.
    pub fn audio(&self) -> AudioMux<'a> {
        self.audio
    }

    /// Constructs the required inputs for CopyVideoStream.
    pub fn new(input: &'a Path, audio: AudioMux<'a>, output: &'a Path) -> Self {
        Self {
            input,
            output,
            audio,
        }
    }
}
impl private::Sealed for CopyVideoStream<'_> {}
impl Request for CopyVideoStream<'_> {
    type Output = ();
    const OPERATION: &'static str = "copy_video_stream";
}
impl Execute<CopyVideoStream<'_>> for MediaProcessor {
    async fn execute(&self, req: CopyVideoStream<'_>) -> Result<(), MediaError> {
        copy_picture(self, req)
            .await
            .map_err(MediaError::before_publication)
    }
}
/// Build aspect-preserving geometry for the requested exact output raster.
pub(super) fn fit(
    canvas: Canvas,
    framing: Framing,
    alpha: bool,
    op: &'static str,
) -> Result<String, MediaError> {
    let (w, h) = size(canvas, true, op)?;
    Ok(match framing {
        Framing::Contain => {
            let scale = contain_scale(&w.to_string(), &h.to_string(), 2);
            let color = if alpha { "black@0" } else { "black" };
            format!("{scale},pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:color={color}")
        }
        Framing::Cover => format!(
            "crop=w='max(1,min(iw,ih*{w}/{h}/sar))':h='max(1,min(ih,iw*sar*{h}/{w}))':exact=1,scale={w}:{h},setsar=1"
        ),
    })
}
/// Encode or remux into explicit MP4 format and decode the primary stream before publication.
pub(super) async fn finish(
    r: &impl Runner,
    op: &'static str,
    mut cmd: Command,
    path: &Path,
    profile: MediaProfile,
    mix: Option<&super::AudioMix<'_>>,
) -> Result<super::MediaInfo, MediaError> {
    cmd.args(["-movflags", "+faststart", "-f", "mp4"]).arg(path);
    super::render_audio::encode(r, op, cmd, mix).await?;
    probe::verify_container(r, op, path, profile).await
}
/// Trim with an optional canvas while retaining existing audio and video cadence.
async fn trim(r: &impl Runner, req: TrimVideo<'_>) -> Result<(), MediaError> {
    const OP: &str = TrimVideo::OPERATION;
    let cap_us = req.limit.as_micros();
    if cap_us == 0 || cap_us > i64::MAX as u128 {
        return Err(invalid(
            OP,
            "duration must fit the positive microsecond clock",
        ));
    }
    let profile = if probe::metadata(r, req.input, OP).await?.audio().is_some() {
        MediaProfile::Mp4H264Aac
    } else {
        MediaProfile::Video
    };
    tools::render(OP, req.output, async |path| {
        let mut cmd = tools::command(Tool::Ffmpeg);
        tools::input(&mut cmd, tools::VIDEO, req.input, OP)?;
        cmd.args(["-map", "0:V:0", "-map", "0:a:0?", "-t"])
            .arg(format!("{cap_us}us"));
        if let Some(f) = &req.fit {
            cmd.arg("-vf").arg(fit(f.canvas, f.framing, false, OP)?);
        }
        cmd.args([
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-fps_mode",
            "passthrough",
            "-c:a",
            "aac",
        ]);
        finish(r, OP, cmd, path, profile, None).await.map(drop)
    })
    .await
}
/// Reject a short or unreadable output before exposing the staged file.
pub(super) fn check_count(
    info: &super::MediaInfo,
    op: &'static str,
    expected: u64,
) -> Result<(), MediaError> {
    let actual = info
        .picture()
        .and_then(|s| s.frame_count)
        .ok_or_else(|| probe::bad(op, "output has no frame count"))?;
    if actual != expected {
        return Err(Diagnostic::new(
            Stage::Verification,
            Issue::FrameCountMismatch { expected, actual },
        )
        .error(
            op,
            format!("requested {expected} frames; output contains {actual}"),
        ));
    }
    Ok(())
}
/// Validate source geometry and build the exact-frame filter before rendering.
async fn frame_filter(
    r: &impl Runner,
    req: &TrimVideoFrames<'_>,
    op: &'static str,
) -> Result<String, MediaError> {
    let mut filter = format!("fps={}", req.fps);
    if req.padding.is_none() && req.allowed_input_sizes.is_none() {
        return Ok(filter);
    }
    let actual = probe::metadata(r, req.input, op)
        .await?
        .picture()
        .and_then(|p| p.canvas)
        .ok_or_else(|| invalid(op, "source is missing a playable picture with dimensions"))?;
    let (w, h) = (actual.width, actual.height);
    if let Some(sizes) = req.allowed_input_sizes {
        if sizes.is_empty() || sizes.iter().any(|size| size.width == 0 || size.height == 0) {
            return Err(invalid(
                op,
                "allowed input sizes must be a nonempty list of exact positive rasters",
            ));
        }
        if !sizes.contains(&actual) {
            return Err(invalid(
                op,
                &format!("source raster {w}×{h} is outside the allowed input sizes {sizes:?}"),
            ));
        }
    }
    if let Some(canvas) = req.padding {
        let (output_w, output_h) = size(canvas, true, op)?;
        if w > output_w || h > output_h {
            return Err(invalid(
                op,
                &format!("source raster {w}×{h} exceeds the padding canvas {output_w}×{output_h}"),
            ));
        }
        filter.push_str(&format!(",pad={output_w}:{output_h}:(ow-iw)/2:(oh-ih)/2"));
    }
    Ok(filter)
}
/// Convert cadence and validate the exact frame count before committing the output.
async fn trim_frames(r: &impl Runner, req: TrimVideoFrames<'_>) -> Result<(), MediaError> {
    const OP: &str = TrimVideoFrames::OPERATION;
    if req.frames == 0 || req.fps == 0 {
        return Err(invalid(OP, "frame count and frame rate must be positive"));
    }
    let filter = frame_filter(r, &req, OP).await?;
    tools::render(OP, req.output, async |path| {
        let mut cmd = tools::command(Tool::Ffmpeg);
        if req.padding.is_some() {
            cmd.arg("-noautorotate");
        }
        tools::input(&mut cmd, tools::VIDEO, req.input, OP)?;
        cmd.args(["-map", "0:V:0", "-vf"])
            .arg(filter)
            .args(["-an", "-frames:v"])
            .arg(req.frames.to_string())
            .args(["-c:v", "libx264", "-pix_fmt", "yuv420p"]);
        let info = finish(r, OP, cmd, path, MediaProfile::Video, None).await?;
        check_count(&info, OP, u64::from(req.frames))?;
        if let Some(canvas) = req.padding {
            probe::verify_size(&info, OP, canvas)?;
        }
        Ok(())
    })
    .await
}
/// Attach validated audio or strip it while preserving encoded picture packets.
async fn copy_picture(r: &impl Runner, req: CopyVideoStream<'_>) -> Result<(), MediaError> {
    const OP: &str = CopyVideoStream::OPERATION;
    tools::render(OP, req.output, async |path| {
        let mut cmd = tools::command(Tool::Ffmpeg);
        tools::input(&mut cmd, tools::VIDEO, req.input, OP)?;
        if let AudioMux::Replace { input, .. } = req.audio {
            let picture = probe::timing(r, MeasurePictureTiming::new(req.input), OP)
                .await?
                .duration;
            let audio = probe::duration(r, AudioDuration::new(input), OP).await?;
            if audio.saturating_sub(picture) > Duration::from_micros(1) {
                return Err(Diagnostic::new(
                    Stage::Validation,
                    Issue::AudioOverrun { picture, audio },
                )
                .error(
                    OP,
                    format!("audio ends at {audio:?}, picture ends at {picture:?}"),
                ));
            }
            tools::input(&mut cmd, probe::AUDIO, input, OP)?;
            cmd.args([
                "-map",
                "0:V:0",
                "-map",
                "1:a:0",
                "-af",
                "apad",
                "-shortest",
                "-c:a",
                "aac",
            ]);
        } else {
            cmd.args(["-map", "0:V:0", "-an"]);
        }
        cmd.args(["-c:v", "copy"]);
        finish(r, OP, cmd, path, MediaProfile::Video, None).await?;
        if matches!(req.audio, AudioMux::Replace { .. }) {
            probe::verify(r, OP, path, MediaProfile::Audio).await?;
        }
        Ok(())
    })
    .await
}
