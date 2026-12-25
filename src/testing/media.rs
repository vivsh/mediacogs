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
operation!(
    render_image,
    RenderImage,
    Fixture,
    async |r: RenderImage<'_>, f: Fixture| f.publish(r.output).await
);
operation!(
    render_text,
    RenderText,
    Fixture,
    async |r: RenderText<'_>, f: Fixture| f.publish(r.into_output()).await
);
operation!(measure_text, MeasureText, Canvas, async |_, v| Ok(v));
operation!(probe_media, ProbeMedia, MediaInfo, async |_, v| Ok(v));
operation!(validate_media, ValidateMedia, (), async |_, v| Ok(v));
#[cfg(feature = "ffmpeg")]
operation!(
    render_video,
    RenderVideo,
    Fixture,
    async |r: RenderVideo<'_>, f: Fixture| f.publish(r.output.into()).await
);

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
