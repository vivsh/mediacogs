//! Compact, operation-owned diagnostics.
pub use crate::body::DiagnosticExcerpt;
pub use crate::processing::{Diagnostic, InputLocation, Issue, Stage, Tool};
use crate::redact;

/// Stable classification independent of the codec or tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ErrorKind {
    /// Invalid request or occupied output.
    Validation,
    /// Required tool or filter unavailable.
    UnsupportedCapability,
    /// Decoded or rendered data failed the media contract.
    InvalidMedia,
    /// A required external tool failed to execute the operation.
    ToolFailure,
    /// A downloaded or installed package failed verification.
    InvalidPackage,
    /// Native filesystem or runtime I/O failure.
    Io,
    /// Malformed metadata.
    Deserialize,
    /// Failure to retrieve a pinned package over HTTPS.
    Transport,
    /// A bounded resource was exceeded.
    OutputLimitReached,
    /// Failure without a more specific classification.
    Other,
}
/// What this operation can establish about its destination after a failure.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Publication {
    /// The operation has no destination, or the adapter supplied no publication evidence.
    #[default]
    NotApplicable,
    /// This attempt did not publish a result.
    NotCommitted,
    /// The result was published before a subsequent failure.
    Committed,
    /// The commit outcome could not be established. Inspect the destination before retrying.
    Unknown,
}
impl Publication {
    pub(crate) fn from_commit_error(error: &std::io::Error) -> Self {
        use std::io::ErrorKind;
        match error.kind() {
            ErrorKind::AlreadyExists
            | ErrorKind::NotFound
            | ErrorKind::NotADirectory
            | ErrorKind::PermissionDenied
            | ErrorKind::InvalidInput
            | ErrorKind::Unsupported
            | ErrorKind::CrossesDevices
            | ErrorKind::ReadOnlyFilesystem => Self::NotCommitted,
            _ => Self::Unknown,
        }
    }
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
    publication: Publication,
    diagnostic: Option<Diagnostic>,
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
                publication: Publication::NotApplicable,
                diagnostic: None,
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
    #[must_use]
    pub fn with_source(mut self, source: MediaError) -> Self {
        let mut tail = &mut self.inner.source;
        while let Some(node) = tail {
            tail = &mut node.inner.source;
        }
        *tail = Some(source);
        self
    }

    /// Attaches local tool evidence, preserving any previous operation and its causes.
    pub fn with_diagnostic(
        mut self,
        operation: &'static str,
        diagnostic: crate::processing::Diagnostic,
    ) -> Self {
        if self.inner.operation.is_some() {
            self = Self::new(self.kind(), "local media operation failed").with_source(self);
        }
        self.inner.operation = Some(operation);
        self.inner.diagnostic = Some(diagnostic);
        self
    }

    /// Identifies the caller's input when a tool processes one source of a multi-input operation.
    pub(crate) fn with_local_input_index(mut self, index: usize) -> Self {
        if let Some(diagnostic) = self.inner.diagnostic.as_mut() {
            diagnostic.input_index = Some(index);
        }
        self
    }

    /// Borrows local media evidence for this level of the error chain.
    pub fn diagnostic(&self) -> Option<&crate::processing::Diagnostic> {
        self.inner.diagnostic.as_ref()
    }

    /// Attaches the outcome of this attempt's publication.
    pub fn with_publication(mut self, value: Publication) -> Self {
        self.inner.publication = value;
        self
    }

    /// Adds the caller-relative item without replacing more specific nested evidence.
    pub(crate) fn at_input(mut self, location: InputLocation) -> Self {
        if let Some(diagnostic) = self.inner.diagnostic.as_mut() {
            diagnostic.location.get_or_insert(location);
        }
        self
    }

    /// Returns structured destination evidence for recovery.
    pub fn publication(&self) -> Publication {
        self.inner.publication
    }

    pub(crate) fn before_publication(self) -> Self {
        if self.publication() == Publication::NotApplicable {
            self.with_publication(Publication::NotCommitted)
        } else {
            self
        }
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
