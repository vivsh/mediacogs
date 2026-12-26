use crate::MediaError;
use std::{
    future::Future,
    path::{Path, PathBuf},
};

pub(crate) mod private {
    pub trait Sealed {}
}

/// An operation whose result is determined by its request type.
pub trait Request: private::Sealed + Send {
    /// Value returned after successful validation and execution.
    type Output: Send;
    /// Identifies the operation in diagnostics and scripted expectations.
    const OPERATION: &'static str;
}
/// Typed execution boundary for clients and consumer-owned mocks.
pub trait Execute<R: Request>: Sync {
    /// Runs one operation to completion or returns its diagnostic.
    fn execute(&self, request: R) -> impl Future<Output = Result<R::Output, MediaError>> + Send;
}
/// Absolute spelling prevents relative names from being interpreted as options or URL schemes.
pub(super) fn file(path: &Path) -> Result<PathBuf, std::io::Error> {
    std::path::absolute(path)
}
