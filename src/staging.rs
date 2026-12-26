//! Operation-local filesystem staging with cleanup on success, failure, or cancellation.
use crate::MediaError;
use std::{
    io,
    path::{Path, PathBuf},
};

/// Runs work in a private directory and preserves both operation and cleanup failures.
pub(crate) async fn run<T>(
    operation: &'static str,
    parent: Option<PathBuf>,
    setup_error: impl FnOnce(io::Error) -> MediaError,
    cleanup_error: impl FnOnce(io::Error, bool) -> MediaError,
    work: impl AsyncFnOnce(&Path) -> Result<T, MediaError>,
) -> Result<T, MediaError> {
    let runtime = tokio::runtime::Handle::current();
    let dir = tokio::task::spawn_blocking(move || {
        let mut builder = tempfile::Builder::new();
        builder.prefix(".mediacogs-");
        let dir = match parent {
            Some(parent) => builder.tempdir_in(parent),
            None => builder.tempdir(),
        }?;
        Ok::<_, io::Error>(scopeguard::guard(dir, move |dir| {
            runtime.spawn_blocking(move || {
                if let Err(error) = dir.close() {
                    tracing::error!(
                        operation,
                        kind = ?error.kind(),
                        "staging cleanup failed after cancellation"
                    );
                }
            });
        }))
    })
    .await
    .map_err(io::Error::other)
    .and_then(|result| result)
    .map_err(setup_error)?;
    let result = work(dir.path()).await;
    let cleanup = tokio::task::spawn_blocking(move || {
        let result = scopeguard::ScopeGuard::into_inner(dir).close();
        if let Err(error) = &result {
            tracing::error!(operation, kind = ?error.kind(), "staging cleanup failed");
        }
        result
    })
    .await
    .map_err(io::Error::other)
    .and_then(|result| result);
    match (result, cleanup) {
        (result, Ok(())) => result,
        (Err(error), Err(cleanup)) => Err(error.with_source(cleanup_error(cleanup, false))),
        (Ok(_), Err(cleanup)) => Err(cleanup_error(cleanup, true)),
    }
}

/// Publish an entire verified directory without replacing a concurrent winner.
#[cfg(any(
    all(feature = "ffmpeg", any(target_os = "macos", target_os = "linux")),
    all(
        feature = "downloads",
        any(
            target_os = "linux",
            target_os = "android",
            target_vendor = "apple",
            target_os = "redox"
        )
    )
))]
pub(crate) async fn rename_new(pending: PathBuf, target: PathBuf) -> io::Result<()> {
    tokio::task::spawn_blocking(move || {
        use rustix::fs::{CWD, RenameFlags, renameat_with};
        renameat_with(CWD, &pending, CWD, &target, RenameFlags::NOREPLACE).map_err(io::Error::from)
    })
    .await
    .map_err(io::Error::other)?
}
