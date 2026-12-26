//! Typed media expectations, usable by this crate or a consumer-owned test adapter.
use super::{Fixture, MediaMock, MediaMockBuilder, engine::mismatch};
use crate::{MediaError, processing::*};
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
    #[must_use]
    pub fn after(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }
    /// Transfer the optional outcome and delay to a consumer harness.
    #[must_use]
    pub fn into_parts(self) -> (Option<Result<T, MediaError>>, Duration) {
        (self.result, self.delay)
    }
}
impl<T> From<T> for Reply<T> {
    fn from(value: T) -> Self {
        Self::ok(value)
    }
}

/// A scriptable request. The sealed local request type determines its response.
pub trait ScriptedRequest: Request + Sized {
    /// Owned fixture or typed observation.
    type Response: Send + 'static;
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
            f.publish($request::OPERATION, r.output().into()).await
        });
    };
    ($method:ident, $request:ident, image) => {
        operation!($method, $request, Fixture, async |r: $request<'_>, f: Fixture| {
            f.publish($request::OPERATION, r.into_output()).await
        });
    };
    ($method:ident, $request:ident, observe) => {
        operation!($method, $request, <$request<'static> as Request>::Output, async |_, v| Ok(v));
    };
    ($method:ident, $request:ident, $response:ty, $apply:expr) => {
        impl ScriptedRequest for $request<'_> {
            type Response = $response;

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
macro_rules! operations {
    ($($(#[$attribute:meta])* $method:ident: $request:ident($($args:tt)*);)*) => {
        /// A borrowed view of the request. Only the matcher survives execution.
        #[non_exhaustive]
        pub enum MediaCall<'a> {
            $(
                $(#[$attribute])*
                #[doc = concat!("Inspect the ", stringify!($request), " request.")]
                $request(&'a $request<'a>),
            )*
        }
        $(
            $(#[$attribute])*
            operation!($method, $request, $($args)*);
        )*
    };
}

operations! {
#[cfg(feature = "ffmpeg")]
inspect_video: InspectVideo(observe);
#[cfg(feature = "ffmpeg")]
inspect_audio: InspectAudio(observe);
#[cfg(feature = "ffmpeg")]
detect_scene_changes: DetectSceneChanges(observe);
#[cfg(feature = "ffmpeg")]
detect_black_frames: DetectBlackFrames(observe);
#[cfg(feature = "ffmpeg")]
detect_frozen_frames: DetectFrozenFrames(observe);
#[cfg(feature = "ffmpeg")]
measure_motion: MeasureMotion(observe);
#[cfg(feature = "ffmpeg")]
detect_silence: DetectSilence(observe);
#[cfg(feature = "ffmpeg")]
audio_waveform: AudioWaveform(observe);
#[cfg(feature = "ffmpeg")]
measure_loudness: MeasureLoudness(observe);
#[cfg(feature = "ffmpeg")]
contact_sheet: ContactSheet(image);

compare_frames: CompareFrames(observe);
#[cfg(feature = "ffmpeg")]
extract_frames: ExtractFrames(Vec<Fixture>, async |r: ExtractFrames<'_>, v: Vec<Fixture>| {
        if v.len() != r.frames().len() {
            return Err(mismatch("wrong number of frames"));
        }
        publish_frames(r.directory(), v).await
    });
encode_image: EncodeImage(Fixture, async |_: EncodeImage<'_>, f: Fixture| f.read(EncodeImage::OPERATION).await);
write_image: WriteImage(Fixture, async |r: WriteImage<'_>, f: Fixture| {
        f.publish(WriteImage::OPERATION, r.into_output())
            .await
            .map_err(MediaError::before_publication)
    });

measure_text: MeasureText(observe);
probe_media: ProbeMedia(observe);
validate_media: ValidateMedia(observe);
#[cfg(feature = "ffmpeg")]
render_video: RenderVideo(Fixture, async |r: RenderVideo<'_>, f: Fixture| {
        if let VideoOutput::PngSequence { directory } = r.output() {
            let Fixture::File(source) = f else {
                return Err(mismatch("PNG sequence requires a fixture directory"));
            };
            let io = |e| crate::processing::io_error("mock_frames", Stage::Render, e);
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
            publish_frames(directory, frames).await
        } else {
            f.publish(RenderVideo::OPERATION, ImageOutput::File(r.output().path()))
                .await
        }
    });
#[cfg(feature = "ffmpeg")]
video_thumbnail: VideoThumbnail(image);
#[cfg(feature = "ffmpeg")]
extract_last_frame: ExtractLastFrame(file);
#[cfg(feature = "ffmpeg")]
render_audio: RenderAudio(Fixture, async |r: RenderAudio<'_>, f: Fixture| f
        .publish(RenderAudio::OPERATION, r.output().into())
        .await);
#[cfg(feature = "ffmpeg")]
trim_video: TrimVideo(file);
#[cfg(feature = "ffmpeg")]
trim_video_frames: TrimVideoFrames(file);
#[cfg(feature = "ffmpeg")]
copy_video_stream: CopyVideoStream(file);
#[cfg(feature = "ffmpeg")]
audio_duration: AudioDuration(observe);
#[cfg(feature = "ffmpeg")]
count_audio_samples: CountAudioSamples(observe);
#[cfg(feature = "ffmpeg")]
measure_picture_timing: MeasurePictureTiming(observe);
#[cfg(feature = "ffmpeg")]
detect_audible_span: DetectAudibleSpan(observe);
}

impl MediaMockBuilder {
    /// Add an inspected step to the current branch.
    #[must_use]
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
        Execute::execute(self, request).await
    }
}
impl<R: ScriptedRequest> Execute<R> for MediaMock {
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
            f.publish(
                "mock_frames",
                ImageOutput::File(&dir.join(format!("{n:06}.png"))),
            )
            .await?
        }
        Ok(())
    })
    .await
}
