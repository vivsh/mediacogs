use super::diagnostic::*;
use crate::MediaError;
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
    let output =
        super::client::file(output).map_err(|e| io_error(op, LocalStage::Validation, e))?;
    let parent = output
        .parent()
        .ok_or_else(|| {
            LocalMediaDiagnostic::new(LocalStage::Validation, LocalIssue::InvalidRequest)
                .error(op, "Output requires a filename")
        })?
        .to_owned();
    staged(
        op,
        Some(parent),
        LocalStage::Render,
        "Output already committed",
        async |dir| {
            let path = dir.join("result");
            if directory {
                tokio::fs::create_dir(&path)
                    .await
                    .map_err(|e| io_error(op, LocalStage::Render, e))?;
                produce(&path).await?;
                return exclusive(op, path, output).await;
            }
            produce(&path).await?;
            let meta = tokio::fs::metadata(&path)
                .await
                .map_err(|e| io_error(op, LocalStage::Verification, e))?;
            if meta.len() == 0 {
                return Err(LocalMediaDiagnostic::new(
                    LocalStage::Verification,
                    LocalIssue::EmptyOutput,
                )
                .error(op, "Render produced an empty file"));
            }
            tokio::fs::hard_link(&path, output)
                .await
                .map_err(|e| io_error(op, LocalStage::Commit, e))
        },
    )
    .await
}

/// Run an operation in a private directory. Cancelled calls still report failed cleanup to the operator.
pub(super) async fn staged<T>(
    op: &'static str,
    parent: Option<std::path::PathBuf>,
    stage: LocalStage,
    completed: &'static str,
    work: impl AsyncFnOnce(&Path) -> Result<T, MediaError>,
) -> Result<T, MediaError> {
    crate::staging::run(
        op,
        parent,
        |error| io_error(op, stage, error),
        |error, succeeded| {
            if succeeded {
                LocalMediaDiagnostic::new(
                    LocalStage::Cleanup,
                    LocalIssue::Io(error.kind(), error.raw_os_error()),
                )
                .error(
                    op,
                    format!("{completed}; removing the staging directory failed"),
                )
            } else {
                io_error(op, LocalStage::Cleanup, error)
            }
        },
        work,
    )
    .await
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
            .map_err(|e| io_error(op, LocalStage::Commit, e))
    }
    #[cfg(not(all(feature = "ffmpeg", any(target_os = "macos", target_os = "linux"))))]
    {
        drop((source, output));
        Err(
            LocalMediaDiagnostic::new(LocalStage::Commit, LocalIssue::IncompatibleBuild)
                .error(op, "no exclusive directory rename support on this platform"),
        )
    }
}
