use super::diagnostic::*;
use crate::{MediaError, error::Publication};
use std::path::Path;
/// Stage in a private sibling directory. Only link a verified, nonempty result at the destination.
pub(crate) async fn render<F>(op: &'static str, output: &Path, produce: F) -> Result<(), MediaError>
where
    F: AsyncFnOnce(&Path) -> Result<(), MediaError>,
{
    publish(op, output, false, produce).await
}
pub(crate) async fn publish<F>(
    op: &'static str,
    output: &Path,
    directory: bool,
    produce: F,
) -> Result<(), MediaError>
where
    F: AsyncFnOnce(&Path) -> Result<(), MediaError>,
{
    let output = super::client::file(output)
        .map_err(|e| io_error(op, Stage::Validation, e).before_publication())?;
    let parent = output
        .parent()
        .ok_or_else(|| {
            Diagnostic::new(Stage::Validation, Issue::InvalidRequest)
                .error(op, "Output requires a filename")
                .before_publication()
        })?
        .to_owned();
    crate::staging::run(
        op,
        Some(parent),
        |error| io_error(op, Stage::Render, error),
        |error, committed| publication_cleanup(op, error, committed),
        async |dir| {
            let path = dir.join("result");
            if directory {
                tokio::fs::create_dir(&path)
                    .await
                    .map_err(|e| io_error(op, Stage::Render, e))?;
                produce(&path).await?;
                return exclusive(op, path, output).await;
            }
            produce(&path).await?;
            let meta = tokio::fs::metadata(&path)
                .await
                .map_err(|e| io_error(op, Stage::Verification, e))?;
            if meta.len() == 0 {
                return Err(Diagnostic::new(Stage::Verification, Issue::EmptyOutput)
                    .error(op, "Render produced an empty file"));
            }
            tokio::fs::hard_link(&path, output)
                .await
                .map_err(|e| commit_error(op, e))
        },
    )
    .await
    .map_err(MediaError::before_publication)
}

/// Run an operation in a private directory. Cancelled calls still report failed cleanup to the operator.
#[cfg(feature = "ffmpeg")]
pub(super) async fn staged<T>(
    op: &'static str,
    parent: Option<std::path::PathBuf>,
    stage: Stage,
    completed: &'static str,
    work: impl AsyncFnOnce(&Path) -> Result<T, MediaError>,
) -> Result<T, MediaError> {
    crate::staging::run(
        op,
        parent,
        |error| io_error(op, stage, error),
        |error, succeeded| cleanup_error(op, error, succeeded.then_some(completed)),
        work,
    )
    .await
}

/// Describe the final target, independently of any successful scratch work.
fn publication_cleanup(op: &'static str, error: std::io::Error, committed: bool) -> MediaError {
    cleanup_error(op, error, committed.then_some("Output already committed")).with_publication(
        if committed {
            Publication::Committed
        } else {
            Publication::NotCommitted
        },
    )
}

fn cleanup_error(
    op: &'static str,
    error: std::io::Error,
    completed: Option<&'static str>,
) -> MediaError {
    if let Some(completed) = completed {
        return Diagnostic::new(
            Stage::Cleanup,
            Issue::Io(error.kind(), error.raw_os_error()),
        )
        .error(
            op,
            format!("{completed}; removing the staging directory failed"),
        );
    }
    io_error(op, Stage::Cleanup, error)
}

fn commit_error(op: &'static str, error: std::io::Error) -> MediaError {
    let publication = Publication::from_commit_error(&error);
    io_error(op, Stage::Commit, error).with_publication(publication)
}

async fn exclusive(
    op: &'static str,
    source: std::path::PathBuf,
    output: std::path::PathBuf,
) -> Result<(), MediaError> {
    #[cfg(all(feature = "ffmpeg", any(target_os = "macos", target_os = "linux")))]
    {
        crate::staging::rename_new(source, output)
            .await
            .map_err(|e| commit_error(op, e))
    }
    #[cfg(not(all(feature = "ffmpeg", any(target_os = "macos", target_os = "linux"))))]
    {
        drop((source, output));
        Err(Diagnostic::new(Stage::Commit, Issue::IncompatibleBuild)
            .error(op, "no exclusive directory rename support on this platform"))
    }
}

#[cfg(test)]
#[path = "tests/publish.rs"]
mod tests;
