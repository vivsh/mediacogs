use super::{
    AudioPlacement, Effect, Framing, ImageInput, Layer, MediaProcessor, Rect, Tool, Transition,
    client::{ExecuteLocal, LocalRequest, private},
    image::{invalid, size},
    probe::{self, MediaProfile},
    still_clip, tools, video, video_audio, video_composition,
    video_edits::Timeline,
};
use crate::{Canvas, MediaError};
use std::{path::Path, process::Command};
pub(super) const OP: &str = "render_video";
/// Normalization policy for moving primary clips.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ClipTiming {
    /// Use actual decoded frames at output cadence.
    #[default]
    Decoded,
    /// Round the reported duration of each clip and permit one trailing frame of padding.
    Duration,
}
/// Base audio for the picture timeline. Independent placements are mixed afterwards.
#[derive(Debug, Clone, Copy, Default)]
pub enum VideoAudio<'a> {
    /// Align each clip's first audio stream with its picture and crossfade dissolves.
    #[default]
    Embedded,
    /// Ignore clip audio.
    Silent,
    /// Trim or pad an external soundtrack to the final picture. Preserve the
    /// AAC-compatible sample rate and channels unless mixing in placements.
    Replace(&'a Path),
}
/// One primary picture source. Only stills support camera movement.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Clip<'a> {
    /// A local video, optionally contributing embedded audio.
    Video {
        /// Local video path.
        path: &'a Path,
        /// Camera movement is currently limited to stills.
        crops: Option<(Rect, Rect)>,
    },
    /// A still repeated at the output cadence.
    Image {
        /// Borrowed still.
        input: ImageInput<'a>,
        /// Positive duration in frames.
        frames: u32,
        /// First and last source rectangles.
        crops: Option<(Rect, Rect)>,
    },
}
impl<'a> From<&'a Path> for Clip<'a> {
    fn from(path: &'a Path) -> Self {
        Self::Video { path, crops: None }
    }
}
impl<'a> From<&'a std::path::PathBuf> for Clip<'a> {
    fn from(path: &'a std::path::PathBuf) -> Self {
        Self::Video { path, crops: None }
    }
}
impl<'a> Clip<'a> {
    /// Uses the primary picture of a local video.
    pub fn video(path: &'a Path) -> Self {
        Self::Video { path, crops: None }
    }
    /// Uses a borrowed file or encoded image for an exact number of frames.
    pub fn image(input: impl Into<ImageInput<'a>>, frames: u32) -> Self {
        Self::Image {
            input: input.into(),
            frames,
            crops: None,
        }
    }
    /// Interpolates source crops over a still. Execution rejects camera moves on video.
    pub fn with_pan_zoom(mut self, start: Rect, end: Rect) -> Self {
        match &mut self {
            Self::Image { crops, .. } | Self::Video { crops, .. } => *crops = Some((start, end)),
        }
        self
    }
}
/// Renders ordered clips on one picture clock. Defaults to 24 fps and embedded audio.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct RenderVideo<'a> {
    /// Ordered clips, including repeats.
    pub clips: Vec<Clip<'a>>,
    /// New MP4 destination.
    pub output: &'a Path,
    /// Output dimensions, defaulting to the opening clip.
    pub canvas: Option<Canvas>,
    /// Fit rule for each clip.
    pub framing: Framing,
    /// Playback frame rate.
    pub fps: u32,
    /// Moving clip duration policy.
    pub timing: ClipTiming,
    /// Base soundtrack.
    pub audio: VideoAudio<'a>,
    /// Additional sources on the final output clock.
    pub audio_placements: Vec<AudioPlacement<'a>>,
    /// Layers in paint order.
    pub layers: Vec<Layer<'a>>,
    /// Dissolves by boundary in request order.
    pub transitions: Vec<(usize, Transition)>,
    /// Effects applied after all layers.
    pub effects: Vec<Effect>,
    /// Optional positive playback cap.
    pub max_seconds: Option<u16>,
}
impl<'a> RenderVideo<'a> {
    /// Borrows all requested primary clips in playback order, before any cap.
    pub fn clips(&self) -> &[Clip<'a>] {
        &self.clips
    }
    /// Borrows the layers in paint order.
    pub fn layers(&self) -> &[Layer<'a>] {
        &self.layers
    }
    /// Takes primary clips (or video paths) in order and a new MP4 destination.
    /// Execution requires at least one clip and a positive cadence. The default is
    /// 24 fps, contain framing, decoded timing and synchronized embedded audio.
    pub fn new(clips: impl IntoIterator<Item = impl Into<Clip<'a>>>, output: &'a Path) -> Self {
        Self {
            clips: clips.into_iter().map(Into::into).collect(),
            output,
            canvas: None,
            framing: Framing::Contain,
            fps: 24,
            timing: ClipTiming::Decoded,
            audio: VideoAudio::Embedded,
            audio_placements: Vec::new(),
            layers: Vec::new(),
            transitions: Vec::new(),
            effects: Vec::new(),
            max_seconds: None,
        }
    }
    /// Output dimensions, defaulting to the opening clip.
    pub fn with_canvas(mut self, value: Canvas) -> Self {
        self.canvas = Some(value);
        self
    }
    /// Fit rule for each clip.
    pub fn with_framing(mut self, value: Framing) -> Self {
        self.framing = value;
        self
    }
    /// Playback frame rate.
    pub fn with_fps(mut self, value: u32) -> Self {
        self.fps = value;
        self
    }
    /// Sets how moving clip lengths are resolved.
    pub fn with_timing(mut self, value: ClipTiming) -> Self {
        self.timing = value;
        self
    }
    /// Selects the base audio independently of additional placements.
    pub fn with_audio(mut self, audio: VideoAudio<'a>) -> Self {
        self.audio = audio;
        self
    }
    /// Mixes one source at a sample position on the finished timeline.
    pub fn with_audio_placement(mut self, placement: AudioPlacement<'a>) -> Self {
        self.audio_placements.push(placement);
        self
    }
    /// Paints a layer above previously added layers.
    pub fn with_layer(mut self, layer: Layer<'a>) -> Self {
        self.layers.push(layer);
        self
    }
    /// Applies a transition between the zero-based clip index and the clip immediately after it.
    /// Each boundary accepts at most one transition.
    pub fn with_transition_after(mut self, index: usize, transition: Transition) -> Self {
        self.transitions.push((index, transition));
        self
    }
    /// Appends an effect on the output picture after layers, in insertion order.
    pub fn with_effect(mut self, effect: Effect) -> Self {
        self.effects.push(effect);
        self
    }
    /// Caps playback after transitions. Without transitions, later clips beyond
    /// the cap are left unopened. Zero is invalid.
    pub fn with_max_seconds(mut self, value: u16) -> Self {
        self.max_seconds = Some(value);
        self
    }
}
impl private::Sealed for RenderVideo<'_> {}
impl LocalRequest for RenderVideo<'_> {
    type Output = ();
}
impl ExecuteLocal<RenderVideo<'_>> for MediaProcessor {
    async fn execute(&self, req: RenderVideo<'_>) -> Result<(), MediaError> {
        render(self, req).await
    }
}

async fn render(r: &MediaProcessor, req: RenderVideo<'_>) -> Result<(), MediaError> {
    if req.clips.is_empty() {
        return Err(invalid(OP, "video requires at least one clip"));
    }
    if req.fps == 0 || req.fps > i32::MAX as u32 || req.max_seconds == Some(0) {
        return Err(invalid(
            OP,
            "duration and frame rate must be positive and fit signed 32-bit limits",
        ));
    }
    // Validate the request even when a playback cap leaves some files unopened.
    for (i, clip) in req.clips.iter().enumerate() {
        let reason = match clip {
            Clip::Image { frames, .. } if *frames == 0 || *frames > i32::MAX as u32 => {
                "still frame count must be positive and fit signed 32-bit limits"
            }
            Clip::Video { crops: Some(_), .. } => "pan/zoom requires a still image",
            _ => continue,
        };
        return Err(invalid(OP, reason).with_local_input_index(i));
    }
    let (timeline, infos) = Timeline::plan(r, OP, &req).await?;
    let n = infos.len();
    let canvas = req.canvas.or_else(|| infos[0].as_ref()?.picture()?.canvas);
    tools::render(OP, req.output, async |path| {
        let mut cmd = tools::command(Tool::Ffmpeg);
        let mut graph = String::new();
        let canvas = inputs(
            r,
            &req,
            path,
            canvas,
            &mut cmd,
            &mut graph,
            timeline.as_ref(),
        )
        .await?;
        let (first_input, audio) = if let Some(t) = timeline.as_ref() {
            t.append_picture(&mut graph, req.fps);
            video_audio::append(r, &req, &infos, t, &mut cmd, &mut graph).await?
        } else {
            for i in 0..n {
                graph.push_str(&format!("[c{i}]"));
            }
            graph.push_str(&format!(
                "concat=n={n}:v=1:a=0,settb=1/{},setpts=N[picture]",
                req.fps
            ));
            (n, false)
        };
        let target = video_composition::Target {
            dimensions: size(canvas, true, OP)?,
            first_input,
            omitted_inputs: req.clips.len() - n,
            fps: req.fps,
            frames: timeline.as_ref().map(|t| t.frames),
        };
        let picture =
            video_composition::append(r, OP, (&mut cmd, &mut graph), path, target, req.layers)
                .await?;
        let output = if let Some(t) = &timeline {
            t.append_effects(&mut graph, &picture, &req.effects);
            "v"
        } else {
            &picture
        };
        cmd.args([
            "-filter_complex",
            &graph,
            "-map",
            &format!("[{output}]"),
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-fps_mode",
            "passthrough",
        ]);
        let profile = if audio {
            cmd.args(["-map", "[soundtrack]", "-c:a", "aac"]);
            MediaProfile::Mp4H264Aac
        } else {
            cmd.arg("-an");
            MediaProfile::Video
        };
        video::finish(r, OP, cmd, path, profile).await?;
        probe::verify_size(r, OP, path, canvas).await?;
        if let Some(t) = timeline {
            video::check_count(r, OP, path, t.frames).await?;
        }
        Ok(())
    })
    .await
}

async fn inputs(
    r: &MediaProcessor,
    req: &RenderVideo<'_>,
    path: &Path,
    mut canvas: Option<Canvas>,
    cmd: &mut Command,
    graph: &mut String,
    timeline: Option<&Timeline>,
) -> Result<Canvas, MediaError> {
    let fps = req.fps;
    let format = if !req.transitions.is_empty() || !req.effects.is_empty() {
        "yuv444p"
    } else {
        "yuv420p"
    };
    let missing = || invalid(OP, "opening clip has no raster");
    let n = timeline.map_or(req.clips.len(), Timeline::clip_count);
    for (i, clip) in req.clips.iter().take(n).enumerate() {
        let indexed = |e: MediaError| e.with_local_input_index(i);
        let filters = match clip {
            Clip::Video { path, .. } => {
                tools::input(cmd, tools::VIDEO, path, OP).map_err(indexed)?;
                let fit = video::fit(canvas.ok_or_else(missing)?, req.framing, OP)?;
                let pad = if req.timing == ClipTiming::Duration {
                    ",tpad=stop=1:stop_mode=clone"
                } else {
                    ""
                };
                format!("setpts=PTS-STARTPTS,fps={fps},{fit}{pad}")
            }
            Clip::Image {
                input,
                frames,
                crops,
            } => {
                let (source, c, filter) = still_clip::stage(
                    r,
                    *input,
                    i,
                    path,
                    crops.as_ref(),
                    *frames,
                    (canvas, req.framing),
                )
                .await
                .map_err(indexed)?;
                canvas = Some(c);
                cmd.arg("-framerate").arg(fps.to_string());
                tools::input(cmd, "png_pipe", &source, OP).map_err(indexed)?;
                filter
            }
        };
        graph.push_str(&format!(
            "[{i}:V:0]{filters},setsar=1,format={format},settb=1/{fps},setpts=N[c{i}];"
        ));
    }
    canvas.ok_or_else(missing)
}
