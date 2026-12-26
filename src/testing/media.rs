//! Typed media expectations, usable by this crate or a consumer-owned test adapter.
use super::{Fixture, MediaMock, MediaMockBuilder, engine::mismatch};
use crate::*;
use std::{future::Future, time::Duration};

/// Scripted outcome and timing. An absent result explicitly expects cancellation.
pub struct Reply<T> {
    result: Option<Result<T, MediaError>>,
    delay: Duration,
}
impl<T> Reply<T> {
    /// Return a value or publish a fixture.
    pub fn ok(value: T) -> Self {
        Self {
            result: Some(Ok(value)),
            delay: Duration::ZERO,
        }
    }
    /// Return the specified error without touching the destination.
    pub fn error(error: MediaError) -> Self {
        Self {
            result: Some(Err(error)),
            delay: Duration::ZERO,
        }
    }
    /// Keep the request pending until the caller drops it.
    pub fn cancelled() -> Self {
        Self {
            result: None,
            delay: Duration::ZERO,
        }
    }
    /// Wait before applying this reply. A cancelled reply cannot specify a delay.
    pub fn after(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }
    /// Transfer the optional outcome and delay to a consumer harness.
    pub fn into_parts(self) -> (Option<Result<T, MediaError>>, Duration) {
        (self.result, self.delay)
    }
}
impl<T> From<T> for Reply<T> {
    fn from(value: T) -> Self {
        Self::ok(value)
    }
}

/// A borrowed view of the request. Only the matcher survives execution.
#[non_exhaustive]
pub enum MediaCall<'a> {
    /// Report candidate cuts and mean absolute normalized luma changes.
    #[cfg(feature = "ffmpeg")]
    DetectSceneChanges(&'a DetectSceneChanges<'a>),
    /// Find runs with mean luma below or equal to the normalized threshold.
    #[cfg(feature = "ffmpeg")]
    DetectBlackFrames(&'a DetectBlackFrames<'a>),
    /// Find runs of consecutive low-change frames, including the first matching neighbor.
    #[cfg(feature = "ffmpeg")]
    DetectFrozenFrames(&'a DetectFrozenFrames<'a>),
    /// Average absolute luma changes by presentation interval, starting at zero.
    #[cfg(feature = "ffmpeg")]
    MeasureMotion(&'a MeasureMotion<'a>),
    /// Find sample intervals at or below a dBFS threshold on the stereo 48 kHz clock.
    #[cfg(feature = "ffmpeg")]
    DetectSilence(&'a DetectSilence<'a>),
    /// Return minimum and maximum sample across both channels for each time bin.
    #[cfg(feature = "ffmpeg")]
    AudioWaveform(&'a AudioWaveform<'a>),
    /// Measure integrated loudness and true peak for stereo playback.
    #[cfg(feature = "ffmpeg")]
    MeasureLoudness(&'a MeasureLoudness<'a>),
    /// Render a contact sheet.
    #[cfg(feature = "ffmpeg")]
    ContactSheet(&'a ContactSheet<'a>),
    /// Compare two input images.
    CompareFrames(&'a CompareFrames<'a>),
    /// Extract frames into a new directory.
    #[cfg(feature = "ffmpeg")]
    ExtractFrames(&'a ExtractFrames<'a>),
    /// Render a still.
    RenderImage(&'a RenderImage<'a>),
    /// Render a title.
    RenderText(&'a RenderText<'a>),
    /// Measure a title.
    MeasureText(&'a MeasureText<'a>),
    /// Inspect media.
    ProbeMedia(&'a ProbeMedia<'a>),
    /// Validate media.
    ValidateMedia(&'a ValidateMedia<'a>),
    /// Fit a still thumbnail.
    ImageThumbnail(&'a ImageThumbnail<'a>),
    /// Select and fit a displayed frame.
    #[cfg(feature = "ffmpeg")]
    VideoThumbnail(&'a VideoThumbnail<'a>),
    /// Publish the last displayed picture.
    #[cfg(feature = "ffmpeg")]
    ExtractLastFrame(&'a ExtractLastFrame<'a>),
    /// Mix audio tracks.
    #[cfg(feature = "ffmpeg")]
    RenderAudio(&'a RenderAudio<'a>),
    /// Trim by elapsed time.
    #[cfg(feature = "ffmpeg")]
    TrimVideo(&'a TrimVideo<'a>),
    /// Trim by output frame count.
    #[cfg(feature = "ffmpeg")]
    TrimVideoFrames(&'a TrimVideoFrames<'a>),
    /// Copy a picture stream with the requested soundtrack.
    #[cfg(feature = "ffmpeg")]
    CopyVideoStream(&'a CopyVideoStream<'a>),
    /// Measure the audio duration.
    #[cfg(feature = "ffmpeg")]
    AudioDuration(&'a AudioDuration<'a>),
    /// Count decoded samples.
    #[cfg(feature = "ffmpeg")]
    CountAudioSamples(&'a CountAudioSamples<'a>),
    /// Measure displayed picture timing.
    #[cfg(feature = "ffmpeg")]
    MeasurePictureTiming(&'a MeasurePictureTiming<'a>),
    /// Detect sustained audio.
    #[cfg(feature = "ffmpeg")]
    DetectAudibleSpan(&'a DetectAudibleSpan<'a>),
    /// Compose a video.
    #[cfg(feature = "ffmpeg")]
    RenderVideo(&'a RenderVideo<'a>),
}
/// A scriptable request. The sealed local request type determines its response.
pub trait ScriptedRequest: LocalRequest + Sized {
    /// Owned fixture or typed observation.
    type Response: Send + 'static;
    /// Stable diagnostic label, independent of caller data.
    const OPERATION: &'static str;
    /// Inspect the request without transferring or retaining its inputs.
    fn inspect(&self) -> MediaCall<'_>;
    /// Apply a reply, including create-new publication where applicable.
    fn apply(
        self,
        response: Self::Response,
    ) -> impl Future<Output = Result<Self::Output, MediaError>> + Send;
}
type Check = dyn for<'a> Fn(&MediaCall<'a>) -> bool + Send + Sync;
/// Pure request checks called before reservation.
#[derive(Default)]
pub struct MediaMatcher {
    description: String,
    checks: Vec<Box<Check>>,
}
impl MediaMatcher {
    /// A diagnostic label, free of request data.
    pub fn description(&self) -> &str {
        &self.description
    }
    /// Test the current borrowed request. No input is retained.
    pub fn matches(&self, call: &MediaCall<'_>) -> bool {
        self.checks.iter().all(|check| check(call))
    }
}
/// A typed expectation. R identifies the operation without storing a request.
pub struct MediaStep<R: ScriptedRequest> {
    matcher: MediaMatcher,
    reply: Reply<R::Response>,
}
impl<R: ScriptedRequest> MediaStep<R> {
    /// Move the operation label, borrowed-request matcher and reply into an adapter.
    pub fn into_parts(self) -> (&'static str, MediaMatcher, Reply<R::Response>) {
        (R::OPERATION, self.matcher, self.reply)
    }
}
/// Typed constructors for embedding media steps in other test scripts.
pub struct Media;
macro_rules! operation {
    ($method:ident, $request:ident, file) => {
        operation!($method, $request, Fixture, async |r: $request<'_>, f: Fixture| {
            f.publish(r.output.into()).await
        });
    };
    ($method:ident, $request:ident, image) => {
        operation!($method, $request, Fixture, async |r: $request<'_>, f: Fixture| {
            f.publish(r.output).await
        });
    };
    ($method:ident, $request:ident, $value:ty) => {
        operation!($method, $request, $value, async |_, v| Ok(v));
    };
    ($method:ident, $request:ident, $response:ty, $apply:expr) => {
        impl ScriptedRequest for $request<'_> {
            type Response = $response;
            const OPERATION: &'static str = concat!("media.", stringify!($method));

            fn inspect(&self) -> MediaCall<'_> {
                MediaCall::$request(self)
            }

            async fn apply(self, value: Self::Response) -> Result<Self::Output, MediaError> {
                ($apply)(self, value).await
            }
        }

        impl Media {
            #[doc = concat!("Expect one ", stringify!($request), " operation.")]
            pub fn $method(reply: impl Into<Reply<$response>>) -> MediaStep<$request<'static>> {
                MediaStep { matcher: MediaMatcher::default(), reply: reply.into() }
            }
        }

        impl MediaStep<$request<'static>> {
            /// Require a pure predicate on the original borrowed request.
            pub fn matching(
                mut self,
                label: &str,
                check: impl for<'a> Fn(&$request<'a>) -> bool + Send + Sync + 'static,
            ) -> Self {
                if !self.matcher.description.is_empty() {
                    self.matcher.description.push_str(", ");
                }
                self.matcher.description.push_str(label);
                self.matcher.checks.push(Box::new(move |call| {
                    matches!(call, MediaCall::$request(r) if check(r))
                }));
                self
            }
        }

        impl MediaMockBuilder {
            #[doc = concat!("Expect one ", stringify!($request), " operation.")]
            pub fn $method(self, reply: impl Into<Reply<$response>>) -> Self {
                self.media(Media::$method(reply))
            }
        }
    };
}
#[cfg(feature = "ffmpeg")]
operation!(detect_scene_changes, DetectSceneChanges, Vec<(u32, f32)>);
#[cfg(feature = "ffmpeg")]
operation!(
    detect_black_frames,
    DetectBlackFrames,
    Vec<std::ops::Range<u32>>
);
#[cfg(feature = "ffmpeg")]
operation!(
    detect_frozen_frames,
    DetectFrozenFrames,
    Vec<std::ops::Range<u32>>
);
#[cfg(feature = "ffmpeg")]
operation!(measure_motion, MeasureMotion, Vec<f32>);
#[cfg(feature = "ffmpeg")]
operation!(detect_silence, DetectSilence, Vec<std::ops::Range<u64>>);
#[cfg(feature = "ffmpeg")]
operation!(audio_waveform, AudioWaveform, Vec<(f32, f32)>);
#[cfg(feature = "ffmpeg")]
operation!(measure_loudness, MeasureLoudness, Loudness);
#[cfg(feature = "ffmpeg")]
operation!(contact_sheet, ContactSheet, image);

operation!(compare_frames, CompareFrames, [f64; 4]);
#[cfg(feature = "ffmpeg")]
operation!(
    extract_frames,
    ExtractFrames,
    Vec<Fixture>,
    async |r: ExtractFrames<'_>, v: Vec<Fixture>| {
        if v.len() != r.frames.len() {
            return Err(mismatch("wrong number of frames"));
        }
        publish_frames(r.output, v).await
    }
);
operation!(render_image, RenderImage, image);
operation!(image_thumbnail, ImageThumbnail, image);
operation!(
    render_text,
    RenderText,
    Fixture,
    async |r: RenderText<'_>, f: Fixture| f.publish(r.into_output()).await
);
operation!(measure_text, MeasureText, Canvas);
operation!(probe_media, ProbeMedia, MediaInfo);
operation!(validate_media, ValidateMedia, ());
#[cfg(feature = "ffmpeg")]
operation!(
    render_video,
    RenderVideo,
    Fixture,
    async |r: RenderVideo<'_>, f: Fixture| {
        if r.encoding == VideoEncoding::PngSequence {
            let Fixture::File(source) = f else {
                return Err(mismatch("PNG sequence requires a fixture directory"));
            };
            let io = |e| crate::processing::io_error("mock_frames", LocalStage::Render, e);
            let mut reader = tokio::fs::read_dir(&source).await.map_err(io)?;
            let mut frames = Vec::new();
            while reader.next_entry().await.map_err(io)?.is_some() {
                if frames.len() == 4096 {
                    return Err(mismatch("excessive frame count"));
                }
                frames.push(Fixture::file(
                    source.join(format!("{:06}.png", frames.len())),
                ));
            }
            publish_frames(r.output, frames).await
        } else {
            f.publish(ImageOutput::File(r.output)).await
        }
    }
);
#[cfg(feature = "ffmpeg")]
operation!(video_thumbnail, VideoThumbnail, image);
#[cfg(feature = "ffmpeg")]
operation!(extract_last_frame, ExtractLastFrame, file);
#[cfg(feature = "ffmpeg")]
operation!(render_audio, RenderAudio, file);
#[cfg(feature = "ffmpeg")]
operation!(trim_video, TrimVideo, file);
#[cfg(feature = "ffmpeg")]
operation!(trim_video_frames, TrimVideoFrames, file);
#[cfg(feature = "ffmpeg")]
operation!(copy_video_stream, CopyVideoStream, file);
#[cfg(feature = "ffmpeg")]
operation!(audio_duration, AudioDuration, Duration);
#[cfg(feature = "ffmpeg")]
operation!(count_audio_samples, CountAudioSamples, u64);
#[cfg(feature = "ffmpeg")]
operation!(measure_picture_timing, MeasurePictureTiming, PictureTiming);
#[cfg(feature = "ffmpeg")]
operation!(detect_audible_span, DetectAudibleSpan, AudibleSpan);

impl MediaMockBuilder {
    /// Add an inspected step to the current branch.
    pub fn media<R: ScriptedRequest>(mut self, step: MediaStep<R>) -> Self {
        let (name, mut matcher, reply) = step.into_parts();
        let (result, delay) = reply.into_parts();
        let cancelled = result.is_none();
        let outcome = result.unwrap_or_else(|| Err(mismatch("cancelled operation has no result")));
        self.push(
            name,
            std::mem::take(&mut matcher.description),
            matcher,
            outcome,
            delay,
            cancelled,
        );
        self
    }
}
impl MediaMock {
    /// Execute one typed mock operation, including fixture publication.
    pub async fn execute<R: ScriptedRequest>(&self, request: R) -> Result<R::Output, MediaError> {
        ExecuteLocal::execute(self, request).await
    }
}
impl<R: ScriptedRequest> ExecuteLocal<R> for MediaMock {
    async fn execute(&self, request: R) -> Result<R::Output, MediaError> {
        let key = R::OPERATION;
        let mut claim = self.claim::<MediaMatcher, R::Response>(key, |matcher| {
            matcher.matches(&request.inspect())
        })?;
        claim.wait().await;
        let result = match claim.take() {
            Err(scripted) => Err(scripted),
            Ok(response) => {
                let applied = request.apply(response).await;
                if applied.is_err() {
                    self.unexpected(key, format!("failed to apply {}", R::OPERATION));
                }
                applied
            }
        };
        match (result, claim.complete()) {
            (Err(primary), Err(cleanup)) => Err(primary.with_source(cleanup)),
            (result, Ok(())) => result,
            (_, Err(cleanup)) => Err(cleanup),
        }
    }
}

#[cfg(feature = "ffmpeg")]
async fn publish_frames(path: &std::path::Path, frames: Vec<Fixture>) -> Result<(), MediaError> {
    if frames.is_empty() {
        return Err(mismatch("empty image sequence"));
    }
    crate::processing::publish_output("mock_frames", path, true, async |dir| {
        for (n, f) in frames.into_iter().enumerate() {
            f.publish(ImageOutput::File(&dir.join(format!("{n:06}.png"))))
                .await?
        }
        Ok(())
    })
    .await
}
