//! Compact, operation-owned diagnostics.
use crate::{LocalMediaDiagnostic, redact};

/// Stable classification independent of the codec or tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ErrorKind {
    /// Invalid request or occupied output.
    Validation,
    /// Required tool or filter unavailable.
    UnsupportedCapability,
    /// Media or tool result failed validation.
    InvalidResponse,
    /// Malformed metadata.
    Deserialize,
    /// Failure to retrieve a pinned package over HTTPS.
    Transport,
    /// A bounded resource was exceeded.
    OutputLimitReached,
    /// Other filesystem or runtime error.
    Other,
}
/// Diagnostic with an explicit primary and cleanup cause chain.
#[derive(Clone, Debug, thiserror::Error)]
#[error(transparent)]
pub struct MediaError {
    inner: Box<MediaErrorInner>,
}
#[derive(Clone, Debug, thiserror::Error)]
#[error("{}{}{message}", .operation.unwrap_or_default(), if .operation.is_some() { ": " } else { "" })]
struct MediaErrorInner {
    kind: ErrorKind,
    message: String,
    operation: Option<&'static str>,
    local: Option<LocalMediaDiagnostic>,
    #[source]
    source: Option<MediaError>,
}
impl MediaError {
    /// Creates a diagnostic without retaining credentials.
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            inner: Box::new(MediaErrorInner {
                kind,
                message: redact::text(&message.into(), &[]),
                operation: None,
                local: None,
                source: None,
            }),
        }
    }

    #[cfg(feature = "downloads")]
    pub(crate) fn with_operation(mut self, operation: &'static str) -> Self {
        self.inner.operation = Some(operation);
        self
    }

    /// Appends a cause without discarding any existing cause chain.
    pub fn with_source(mut self, source: MediaError) -> Self {
        let mut tail = &mut self.inner.source;
        while let Some(node) = tail {
            tail = &mut node.inner.source;
        }
        *tail = Some(source);
        self
    }

    /// Attaches local tool evidence, preserving any previous operation and its causes.
    pub fn with_local_media(
        mut self,
        operation: &'static str,
        diagnostic: crate::processing::LocalMediaDiagnostic,
    ) -> Self {
        if self.inner.operation.is_some() {
            self = Self::new(self.kind(), "local media operation failed").with_source(self);
        }
        self.inner.operation = Some(operation);
        self.inner.local = Some(diagnostic);
        self
    }

    /// Identifies the caller's input when a tool processes one source of a multi-input operation.
    pub(crate) fn with_local_input_index(mut self, index: usize) -> Self {
        if let Some(diagnostic) = self.inner.local.as_mut() {
            diagnostic.input_index = Some(index);
        }
        self
    }

    /// Borrows local media evidence for this level of the error chain.
    pub fn local_media(&self) -> Option<&crate::processing::LocalMediaDiagnostic> {
        self.inner.local.as_ref()
    }

    /// Returns the stable failure classification.
    pub fn kind(&self) -> ErrorKind {
        self.inner.kind
    }
    /// Returns the static operation name, excluding caller data.
    pub fn operation(&self) -> Option<&'static str> {
        self.inner.operation
    }
    /// Returns this level's useful message, without flattening its causes.
    pub fn message(&self) -> &str {
        &self.inner.message
    }
    /// Returns the next normalized cause; also exposed through std::error::Error::source.
    pub fn source(&self) -> Option<&MediaError> {
        self.inner.source.as_ref()
    }
}

impl MediaError {
    /// Normalize a test adapter or native failure, preserving its source chain.
    pub fn from_error(
        kind: ErrorKind,
        error: &(dyn std::error::Error + 'static),
        secrets: &[&str],
    ) -> Self {
        let mut result = Self::new(kind, redact::text(&error.to_string(), secrets));
        if let Some(source) = error.source() {
            result = result.with_source(Self::from_error(ErrorKind::Other, source, secrets));
        }
        result
    }
}
