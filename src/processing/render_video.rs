use super::{
    AudioMix, Effect, Fit, Framing, ImageInput, Layer, MediaProcessor, Playback, Rect,
    SubtitleTrack, Tool, Transition, VideoEncoding,
    client::{Execute, Request, private},
    image::{invalid, size},
    still_clip, tools, video, video_audio, video_composition,
    video_edits::Timeline,
};
use crate::{Canvas, MediaError};
use std::{ops::Range, path::Path, process::Command, time::Duration};
pub(super) const OP: &str = RenderVideo::OPERATION;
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
pub enum ClipAudio<'a> {
    /// Align each clip's first audio stream with its picture and crossfade dissolves.
    #[default]
    Embedded,
    /// Ignore clip audio.
    Muted,
    /// Trim or pad an external soundtrack to the final picture. Preserve the
    /// AAC-compatible sample rate and channels unless mixing in placements.
    Replace(&'a Path),
}
/// A still held for a positive frame count at the movie cadence.
///
/// Moving-source selection belongs to `VideoClip`.
///
/// ```compile_fail
/// use mediacogs::video::Still;
/// let still = Still::new("card.png", 12);
/// let selection = still.trim(0..4);
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Still<'a> {
    pub(super) input: ImageInput<'a>,
    pub(super) frames: u32,
    pub(super) crops: Option<(Rect, Rect)>,
}
impl<'a> Still<'a> {
    /// Holds an encoded image for the requested number of frames.
    pub fn new(input: impl Into<ImageInput<'a>>, frames: u32) -> Self {
        Self {
            input: input.into(),
            frames,
            crops: None,
        }
    }
    /// Interpolates between two crops in the original image raster.
    #[must_use]
    pub fn pan_zoom(mut self, start: Rect, end: Rect) -> Self {
        self.crops = Some((start, end));
        self
    }
    /// Returns the borrowed encoded image.
    pub fn input(&self) -> ImageInput<'a> {
        self.input
    }
    /// Returns the requested hold length.
    pub fn frames(&self) -> u32 {
        self.frames
    }
    /// Returns the optional start and end camera crops.
    pub fn crops(&self) -> Option<(Rect, Rect)> {
        self.crops
    }
}

/// A local movie with a source range, playback policy and optional camera move.
#[derive(Debug, Clone, PartialEq)]
pub struct VideoClip<'a> {
    pub(super) path: &'a Path,
    pub(super) trim: Option<Range<u32>>,
    pub(super) playback: Playback,
    pub(super) crops: Option<(Rect, Rect)>,
}
impl<'a> VideoClip<'a> {
    /// Uses the primary displayed picture from a local movie.
    pub fn new(path: &'a (impl AsRef<Path> + ?Sized)) -> Self {
        Self {
            path: path.as_ref(),
            trim: None,
            playback: Playback::Original,
            crops: None,
        }
    }
    /// Selects a half-open source range normalized at the output cadence.
    #[must_use]
    pub fn trim(mut self, value: Range<u32>) -> Self {
        self.trim = Some(value);
        self
    }
    /// Changes playback within the selected range.
    #[must_use]
    pub fn playback(mut self, value: Playback) -> Self {
        self.playback = value;
        self
    }
    /// Interpolates between two crops in displayed source coordinates.
    #[must_use]
    pub fn pan_zoom(mut self, start: Rect, end: Rect) -> Self {
        self.crops = Some((start, end));
        self
    }
    /// Returns the source path.
    pub fn path(&self) -> &'a Path {
        self.path
    }
    /// Borrows the optional exact source selection.
    pub fn get_trim(&self) -> Option<&Range<u32>> {
        self.trim.as_ref()
    }
    /// Returns the requested playback policy.
    pub fn get_playback(&self) -> Playback {
        self.playback
    }
    /// Returns the optional start and end camera crops.
    pub fn crops(&self) -> Option<(Rect, Rect)> {
        self.crops
    }
}

/// One primary picture source in a video sequence.
#[derive(Debug, Clone, PartialEq)]
pub enum Clip<'a> {
    /// A still at the movie cadence.
    Still(Still<'a>),
    /// Moving footage.
    Video(VideoClip<'a>),
}
impl<'a> From<Still<'a>> for Clip<'a> {
    fn from(still: Still<'a>) -> Self {
        Self::Still(still)
    }
}
impl<'a> From<VideoClip<'a>> for Clip<'a> {
    fn from(clip: VideoClip<'a>) -> Self {
        Self::Video(clip)
    }
}
impl<'a> From<&'a Path> for Clip<'a> {
    fn from(path: &'a Path) -> Self {
        VideoClip::new(path).into()
    }
}
impl<'a> From<&'a std::path::PathBuf> for Clip<'a> {
    fn from(path: &'a std::path::PathBuf) -> Self {
        VideoClip::new(path).into()
    }
}
impl<'a> From<&'a str> for Clip<'a> {
    fn from(path: &'a str) -> Self {
        VideoClip::new(path).into()
    }
}
impl Clip<'_> {
    /// Both source kinds use the opening camera crop for inferred output geometry.
    pub(super) fn opening_crop(&self) -> Option<Canvas> {
        let (first, _) = match self {
            Self::Video(clip) => clip.crops,
            Self::Still(still) => still.crops,
        }?;
        Some(Canvas::new(first.width, first.height))
    }
}

/// A reusable video composition. Timing and source geometry resolve on each export.
#[derive(Debug, Clone)]
pub struct Video<'a> {
    pub(super) sequence: Vec<(Option<Transition>, Clip<'a>)>,
    pub(super) canvas: Option<Canvas>,
    pub(super) framing: Framing,
    pub(super) fps: u32,
    pub(super) timing: ClipTiming,
    pub(super) limit: Option<Duration>,
    pub(super) layers: Vec<Layer<'a>>,
    pub(super) effects: Vec<(Option<Rect>, Effect<'a>)>,
    pub(super) subtitles: Vec<SubtitleTrack<'a>>,
    pub(super) clip_audio: ClipAudio<'a>,
    pub(super) soundtrack: Option<&'a AudioMix<'a>>,
}
impl Default for Video<'_> {
    fn default() -> Self {
        Self {
            sequence: Vec::new(),
            canvas: None,
            framing: Framing::Contain,
            fps: 24,
            timing: ClipTiming::Decoded,
            limit: None,
            layers: Vec::new(),
            effects: Vec::new(),
            subtitles: Vec::new(),
            clip_audio: ClipAudio::Embedded,
            soundtrack: None,
        }
    }
}
impl<'a, C: Into<Clip<'a>>> FromIterator<C> for Video<'a> {
    fn from_iter<T: IntoIterator<Item = C>>(sources: T) -> Self {
        Self {
            sequence: sources.into_iter().map(|c| (None, c.into())).collect(),
            ..Self::default()
        }
    }
}
impl<'a> Video<'a> {
    /// Starts an empty composition at 24 fps.
    pub fn new() -> Self {
        Self::default()
    }
    /// Appends a source with a straight cut.
    #[must_use]
    pub fn append(mut self, clip: impl Into<Clip<'a>>) -> Self {
        self.sequence.push((None, clip.into()));
        self
    }
    /// Adds an incoming overlap. Execution requires a preceding clip.
    #[must_use]
    pub fn join(mut self, transition: Transition, clip: impl Into<Clip<'a>>) -> Self {
        self.sequence.push((Some(transition), clip.into()));
        self
    }
    /// Borrows all clips and their incoming transitions.
    pub fn sequence(&self) -> &[(Option<Transition>, Clip<'a>)] {
        &self.sequence
    }
    /// Borrows the layers in paint order.
    pub fn layers(&self) -> &[Layer<'a>] {
        &self.layers
    }
    /// Sets both output dimensions and framing.
    #[must_use]
    pub fn fit(mut self, value: Fit) -> Self {
        self.canvas = Some(value.canvas);
        self.framing = value.framing;
        self
    }
    /// Sets exact output dimensions.
    #[must_use]
    pub fn canvas(mut self, value: Canvas) -> Self {
        self.canvas = Some(value);
        self
    }
    /// Sets the fitting rule, including on inferred geometry.
    #[must_use]
    pub fn framing(mut self, value: Framing) -> Self {
        self.framing = value;
        self
    }
    /// Sets the positive integral output frame rate.
    #[must_use]
    pub fn fps(mut self, value: u32) -> Self {
        self.fps = value;
        self
    }
    /// Sets how unedited source lengths are resolved.
    #[must_use]
    pub fn timing(mut self, value: ClipTiming) -> Self {
        self.timing = value;
        self
    }
    /// Caps playback after transitions at the latest whole frame within the limit.
    #[must_use]
    pub fn limit(mut self, value: Duration) -> Self {
        self.limit = Some(value);
        self
    }
    /// Selects the embedded or replacement sound independently of the soundtrack.
    #[must_use]
    pub fn clip_audio(mut self, value: ClipAudio<'a>) -> Self {
        self.clip_audio = value;
        self
    }
    /// Borrows a soundtrack mix for the resulting movie.
    #[must_use]
    pub fn soundtrack(mut self, value: &'a AudioMix<'a>) -> Self {
        self.soundtrack = Some(value);
        self
    }
    /// Appends a selectable text track.
    #[must_use]
    pub fn subtitle_track(mut self, track: SubtitleTrack<'a>) -> Self {
        self.subtitles.push(track);
        self
    }
    /// Paints a layer above previous layers.
    #[must_use]
    pub fn layer(mut self, layer: impl Into<Layer<'a>>) -> Self {
        self.layers.push(layer.into());
        self
    }
    /// Appends a final picture effect.
    #[must_use]
    pub fn effect(mut self, effect: Effect<'a>) -> Self {
        self.effects.push((None, effect));
        self
    }
    /// Limits writes from a final picture effect to a canvas region.
    #[must_use]
    pub fn effect_in(mut self, rect: Rect, effect: Effect<'a>) -> Self {
        self.effects.push((Some(rect), effect));
        self
    }
    /// Returns the requested dimensions before inference.
    pub fn get_canvas(&self) -> Option<Canvas> {
        self.canvas
    }
    /// Returns the fitting rule.
    pub fn get_framing(&self) -> Framing {
        self.framing
    }
    /// Returns the output cadence.
    pub fn get_fps(&self) -> u32 {
        self.fps
    }
    /// Returns the source length policy.
    pub fn get_timing(&self) -> ClipTiming {
        self.timing
    }
    /// Returns the requested duration cap.
    pub fn get_limit(&self) -> Option<Duration> {
        self.limit
    }
    /// Returns the primary sound policy.
    pub fn get_clip_audio(&self) -> ClipAudio<'a> {
        self.clip_audio
    }
    /// Returns the borrowed soundtrack mix.
    pub fn get_soundtrack(&self) -> Option<&'a AudioMix<'a>> {
        self.soundtrack
    }
    /// Borrows the selectable subtitle tracks.
    pub fn subtitles(&self) -> &[SubtitleTrack<'a>] {
        &self.subtitles
    }
    /// Borrows final picture effects with their optional regions.
    pub fn effects(&self) -> &[(Option<Rect>, Effect<'a>)] {
        &self.effects
    }
    /// Exports default H.264 MP4.
    #[must_use]
    pub fn mp4<'r>(&'r self, path: &'r (impl AsRef<Path> + ?Sized)) -> RenderVideo<'r> {
        self.file(path, VideoEncoding::default())
    }
    /// Exports opaque VP9 WebM at CRF 32.
    #[must_use]
    pub fn webm<'r>(&'r self, path: &'r (impl AsRef<Path> + ?Sized)) -> RenderVideo<'r> {
        self.file(
            path,
            VideoEncoding::Vp9 {
                crf: 32,
                alpha: false,
            },
        )
    }
    /// Borrows this plan for one export using an explicit file profile.
    #[must_use]
    pub fn file<'r>(
        &'r self,
        path: &'r (impl AsRef<Path> + ?Sized),
        encoding: VideoEncoding,
    ) -> RenderVideo<'r> {
        RenderVideo {
            video: self,
            output: VideoOutput::File {
                path: path.as_ref(),
                encoding,
            },
            silent: false,
        }
    }
    /// Borrows this plan for one numbered RGBA PNG sequence, published as a directory.
    #[must_use]
    pub fn png_sequence<'r>(
        &'r self,
        directory: &'r (impl AsRef<Path> + ?Sized),
    ) -> RenderVideo<'r> {
        RenderVideo {
            video: self,
            output: VideoOutput::PngSequence {
                directory: directory.as_ref(),
            },
            silent: false,
        }
    }
    pub(super) fn has_transitions(&self) -> bool {
        self.sequence.iter().any(|(join, _)| join.is_some())
    }
}

/// A new file or directory selected for a video export.
#[derive(Debug, Clone, Copy)]
pub enum VideoOutput<'a> {
    /// A single output file with an explicit codec and container.
    File {
        /// Destination path.
        path: &'a Path,
        /// Codec and container profile.
        encoding: VideoEncoding,
    },
    /// A directory of numbered PNG frames.
    PngSequence {
        /// Destination directory.
        directory: &'a Path,
    },
}
impl<'a> VideoOutput<'a> {
    /// Returns the selected new file or directory path.
    pub fn path(self) -> &'a Path {
        match self {
            Self::File { path, .. } | Self::PngSequence { directory: path } => path,
        }
    }
    pub(super) fn alpha(self) -> bool {
        match self {
            Self::File { encoding, .. } => encoding.alpha(),
            Self::PngSequence { .. } => true,
        }
    }
    pub(super) fn encoding(self) -> Option<VideoEncoding> {
        match self {
            Self::File { encoding, .. } => Some(encoding),
            Self::PngSequence { .. } => None,
        }
    }
}

/// A single delivery borrowing a reusable video plan.
#[derive(Debug, Clone, Copy)]
pub struct RenderVideo<'a> {
    pub(super) video: &'a Video<'a>,
    pub(super) output: VideoOutput<'a>,
    silent: bool,
}
impl<'a> RenderVideo<'a> {
    /// Borrows the video composition.
    pub fn video(&self) -> &'a Video<'a> {
        self.video
    }
    /// Describes the destination and profile.
    pub fn output(&self) -> VideoOutput<'a> {
        self.output
    }
    /// Reports whether this delivery excludes all audio.
    pub fn is_silent(&self) -> bool {
        self.silent
    }
    /// Suppresses all audio for this delivery.
    #[must_use]
    pub fn silent(mut self) -> Self {
        self.silent = true;
        self
    }
    pub(super) fn primary_audio(&self) -> ClipAudio<'a> {
        if self.silent {
            ClipAudio::Muted
        } else {
            self.video.clip_audio
        }
    }
    pub(super) fn soundtrack(&self) -> Option<&'a AudioMix<'a>> {
        if self.silent {
            None
        } else {
            self.video.soundtrack
        }
    }
}
impl private::Sealed for RenderVideo<'_> {}
impl Request for RenderVideo<'_> {
    type Output = ();
    const OPERATION: &'static str = "render_video";
}
impl Execute<RenderVideo<'_>> for MediaProcessor {
    async fn execute(&self, req: RenderVideo<'_>) -> Result<(), MediaError> {
        render(self, req)
            .await
            .map_err(MediaError::before_publication)
    }
}

fn validate_plan(request: &RenderVideo<'_>) -> Result<Option<u64>, MediaError> {
    let plan = request.video;
    if plan.sequence.is_empty() {
        return Err(invalid(OP, "video requires at least one clip"));
    }
    if plan.fps == 0 || plan.fps > i32::MAX as u32 {
        return Err(invalid(
            OP,
            "duration and frame rate must be positive and fit signed 32-bit limits",
        ));
    }
    // Validate the request even when a playback cap leaves some files unopened.
    let limit = plan
        .limit
        .map(|duration| {
            let frames = duration.as_nanos() * u128::from(plan.fps) / 1_000_000_000;
            u64::try_from(frames)
                .ok()
                .filter(|&n| n > 0)
                .ok_or_else(|| {
                    invalid(
                        OP,
                        "video cap must contain at least one representable frame",
                    )
                })
        })
        .transpose()?;
    for (i, (transition, clip)) in plan.sequence.iter().enumerate() {
        if transition.is_some_and(|join| i == 0 || join.frames() == 0) {
            return Err(
                invalid(OP, "a positive transition requires a preceding clip")
                    .with_local_input_index(i)
                    .at_input(crate::error::InputLocation::Clip(i)),
            );
        }
        clip.validate().map_err(|e| {
            e.with_local_input_index(i)
                .at_input(crate::error::InputLocation::Clip(i))
        })?;
    }
    if let Some(mix) = plan.soundtrack {
        super::render_audio::validate_mix(mix, OP)?;
    }
    let canvas = plan
        .canvas
        .map(|canvas| size(canvas, true, OP))
        .transpose()?;
    super::picture_effect::validate(&plan.effects, canvas, limit)?;
    super::encoding::validate_subtitle_tracks(&plan.subtitles)?;
    let first_layer = request.soundtrack().is_none().then(|| {
        plan.sequence.len() + usize::from(matches!(request.primary_audio(), ClipAudio::Replace(_)))
    });
    video_composition::validate_structure(&plan.layers, first_layer, OP)?;
    Ok(limit)
}

async fn render(r: &MediaProcessor, req: RenderVideo<'_>) -> Result<(), MediaError> {
    let plan = req.video;
    let limit = validate_plan(&req)?;
    req.output.validate(r, &req).await?;
    let (timeline, infos) = Timeline::plan(r, OP, &req, limit).await?;
    let n = infos.len();
    let canvas = plan
        .canvas
        .or_else(|| plan.sequence[0].1.opening_crop())
        .or_else(|| infos[0].as_ref()?.picture()?.canvas);
    super::publish::publish(
        OP,
        req.output.path(),
        matches!(req.output, VideoOutput::PngSequence { .. }),
        async |path| {
            let mut cmd = tools::command(Tool::Ffmpeg);
            if plan
                .effects
                .iter()
                .any(|(_, e)| matches!(e, Effect::Lut { .. }))
            {
                cmd.current_dir(
                    path.parent()
                        .ok_or_else(|| invalid(OP, "missing staging path"))?,
                );
            }
            let mut graph = String::new();
            let canvas = inputs(
                r,
                &req,
                path,
                canvas,
                (&mut cmd, &mut graph),
                timeline.as_ref(),
                &infos,
            )
            .await?;
            let (first_input, audio) = if let Some(t) = timeline.as_ref() {
                t.append_picture(&mut graph, plan.fps, &plan.sequence);
                video_audio::append(r, &req, &infos, t, &mut cmd, &mut graph).await?
            } else {
                for i in 0..n {
                    graph.push_str(&format!("[c{i}]"));
                }
                graph.push_str(&format!(
                    "concat=n={n}:v=1:a=0,settb=1/{},setpts=N[picture]",
                    plan.fps
                ));
                (n, false)
            };
            let target = video_composition::Target {
                dimensions: size(canvas, true, OP)?,
                first_input,
                alpha: req.output.alpha(),
                omitted_inputs: plan.sequence.len() - n,
                fps: plan.fps,
                frames: timeline.as_ref().map(|t| t.frames),
            };
            let picture = video_composition::append(
                r,
                OP,
                (&mut cmd, &mut graph),
                path,
                target,
                &plan.layers,
            )
            .await?;
            let output = if let Some(t) = &timeline
                && !req.output.alpha()
            {
                super::picture_effect::append(
                    &mut graph,
                    &picture,
                    t.frames,
                    canvas,
                    &plan.effects,
                    path,
                )
                .await?;
                "v"
            } else {
                &picture
            };
            if graph.len() > 125000 {
                return Err(invalid(OP, "composition graph exceeds command budget"));
            }
            let frames = timeline.as_ref().map(|t| t.frames);
            super::encoding::subtitles(
                &mut cmd,
                &plan.subtitles,
                path,
                (frames.unwrap_or_default(), plan.fps),
                req.output.encoding(),
            )
            .await?;
            cmd.args(["-filter_complex", &graph, "-map", &format!("[{output}]")]);
            req.output
                .finish(
                    r,
                    cmd,
                    path,
                    canvas,
                    (frames, plan.fps),
                    (audio, plan.subtitles.len(), req.soundtrack()),
                )
                .await
        },
    )
    .await
}

async fn inputs(
    r: &MediaProcessor,
    req: &RenderVideo<'_>,
    path: &Path,
    mut canvas: Option<Canvas>,
    (cmd, graph): (&mut Command, &mut String),
    timeline: Option<&Timeline>,
    infos: &[Option<super::MediaInfo>],
) -> Result<Canvas, MediaError> {
    let plan = req.video;
    let fps = plan.fps;
    let format = if req.output.alpha() {
        "gbrap"
    } else if plan.has_transitions() || !plan.effects.is_empty() {
        "yuv444p"
    } else {
        "yuv420p"
    };
    let missing = || invalid(OP, "opening clip has no raster");
    let n = timeline.map_or(plan.sequence.len(), Timeline::clip_count);
    for (i, (_, clip)) in plan.sequence.iter().take(n).enumerate() {
        let indexed = |e: MediaError| {
            e.with_local_input_index(i)
                .at_input(crate::error::InputLocation::Clip(i))
        };
        let filters = match clip {
            Clip::Video(VideoClip {
                path,
                playback,
                crops,
                ..
            }) => {
                let alpha = req.output.alpha();
                if alpha
                    && infos[i]
                        .as_ref()
                        .and_then(|info| info.picture())
                        .is_some_and(|s| s.codec == "vp9")
                {
                    video_composition::picture(r, OP, path)
                        .await
                        .map_err(indexed)?
                        .configure_decoder(cmd);
                }
                tools::input(cmd, tools::VIDEO, path, OP).map_err(indexed)?;
                let output = canvas.ok_or_else(missing)?;
                let (edit, fit) = if let Some(t) = timeline.filter(|_| clip.edited()) {
                    let source = t.sources[i].as_ref().ok_or_else(missing)?;
                    let edit = playback.picture(i, &source.0, t.lengths[i], fps);
                    let fit = still_clip::camera(
                        crops.as_ref(),
                        source.1,
                        output,
                        t.lengths[i] as u32,
                        plan.framing,
                        alpha,
                    )
                    .map_err(indexed)?;
                    (edit, fit)
                } else {
                    (String::new(), video::fit(output, plan.framing, alpha, OP)?)
                };

                let pad = if !clip.edited() && plan.timing == ClipTiming::Duration {
                    ",tpad=stop=1:stop_mode=clone"
                } else {
                    ""
                };
                let rgb = if alpha { "format=gbrap," } else { "" };
                format!("setpts=PTS-STARTPTS,fps={fps}{edit},{rgb}{fit}{pad}")
            }
            Clip::Still(Still {
                input,
                frames,
                crops,
                ..
            }) => {
                let (source, c, filter) = still_clip::stage(
                    r,
                    *input,
                    i,
                    path,
                    crops.as_ref(),
                    *frames,
                    (canvas, plan.framing, req.output.alpha()),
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
