use crate::{DiagnosticExcerpt, ErrorKind, MediaError};
use std::io;

/// Executable responsible for local diagnostic evidence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    /// FFmpeg media processor.
    Ffmpeg,
    /// FFprobe stream inspector.
    Ffprobe,
}

/// Boundary at which a local operation failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Stage {
    /// Executable discovery and capability checks.
    Discovery,
    /// Request and input checks.
    Validation,
    /// Measurement of an input.
    Probe,
    /// Transformation of media.
    Render,
    /// Verification before output publication.
    Verification,
    /// Create-new publication of the verified file.
    Commit,
    /// Removal of staging files.
    Cleanup,
}

/// Machine-readable explanation independent of a tool's translated stderr.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Issue {
    /// Required executable is absent.
    MissingTool,
    /// The executable lacks a required capability.
    IncompatibleBuild,
    /// Caller supplied invalid options.
    InvalidRequest,
    /// Native I/O kind and OS code when available.
    Io(io::ErrorKind, Option<i32>),
    /// Tool exited unsuccessfully or reported an error on stderr.
    ProcessFailure,
    /// Required probe evidence is missing or malformed.
    MalformedProbe,
    /// Media violates the requested format.
    InvalidMedia,
    /// An operation produced no usable output.
    EmptyOutput,
    /// Output path is already occupied.
    TargetExists,
    /// Tool output exceeded the operation's evidence budget.
    OutputLimit,
    /// Expected and observed picture frame counts.
    FrameCountMismatch {
        /// Requested frame count.
        expected: u64,
        /// Observed frame count.
        actual: u64,
    },
    /// Replacement audio extends beyond the picture.
    AudioOverrun {
        /// Available picture duration.
        picture: std::time::Duration,
        /// Requested audio duration.
        audio: std::time::Duration,
    },
    /// Expected and observed raster dimensions.
    SizeMismatch {
        /// Requested dimensions.
        expected: crate::Canvas,
        /// Observed dimensions.
        actual: crate::Canvas,
    },
}

/// Identifies the logical caller input, independently of tool argument numbering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum InputLocation {
    /// Still composition base.
    Base,
    /// Primary picture by position.
    Clip(usize),
    /// Layer by paint order.
    Layer(usize),
    /// Mask for a paint layer.
    Mask(usize),
    /// Caption cue in a layer.
    Cue {
        /// Layer index.
        layer: usize,
        /// Cue index.
        cue: usize,
    },
    /// Selectable subtitle track.
    SubtitleTrack(usize),
    /// Primary replacement soundtrack.
    ReplacementAudio,
    /// Sequential audio source.
    AudioClip(usize),
    /// Positioned audio source.
    Placement(usize),
    /// Effect in insertion order.
    Effect(usize),
    /// Other caller input with an ordinal.
    Input(usize),
}

/// Structured evidence. Stderr is bounded and available only by explicit access.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Diagnostic {
    /// Boundary that detected the issue.
    pub stage: Stage,
    /// Stable reason for the failure.
    pub issue: Issue,
    /// Executable involved, when applicable.
    pub tool: Option<Tool>,
    /// Index of the offending input if known.
    pub input_index: Option<usize>,
    /// Caller-relative location when it is known.
    pub location: Option<InputLocation>,
    /// Native exit code when the child exited normally.
    pub exit_code: Option<i32>,
    /// Terminating Unix signal when available.
    pub signal: Option<i32>,
    pub(super) stderr: Option<DiagnosticExcerpt>,
}
impl Diagnostic {
    /// Constructs evidence for an adapter or typed mock.
    pub fn new(stage: Stage, issue: Issue) -> Self {
        Self {
            stage,
            issue,
            tool: None,
            input_index: None,
            location: None,
            exit_code: None,
            signal: None,
            stderr: None,
        }
    }
    /// Explicit access to sanitized stderr, which may still describe private media.
    pub fn stderr(&self) -> Option<&DiagnosticExcerpt> {
        self.stderr.as_ref()
    }

    /// Classify this local issue and attach it to a provider-independent media error.
    pub(crate) fn error(self, op: &'static str, msg: impl Into<String>) -> MediaError {
        let kind = match self.issue {
            Issue::InvalidRequest | Issue::TargetExists | Issue::AudioOverrun { .. } => {
                ErrorKind::Validation
            }
            Issue::MissingTool | Issue::IncompatibleBuild => ErrorKind::UnsupportedCapability,
            Issue::MalformedProbe => ErrorKind::Deserialize,
            Issue::OutputLimit => ErrorKind::OutputLimitReached,
            Issue::Io(..) => ErrorKind::Io,
            Issue::ProcessFailure => ErrorKind::ToolFailure,
            _ => ErrorKind::InvalidMedia,
        };
        MediaError::new(kind, msg).with_diagnostic(op, self)
    }
}

pub(crate) fn io_error(op: &'static str, stage: Stage, e: io::Error) -> MediaError {
    let issue = if stage == Stage::Commit && e.kind() == io::ErrorKind::AlreadyExists {
        Issue::TargetExists
    } else {
        Issue::Io(e.kind(), e.raw_os_error())
    };
    Diagnostic::new(stage, issue).error(op, format!("{stage:?} I/O failed: {e}"))
}
