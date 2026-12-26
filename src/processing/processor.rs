use super::{Execute, Request, diagnostic::*, tools};
use crate::MediaError;
use std::path::{Path, PathBuf};
/// Audio and video processor with a verified, immutable FFmpeg and ffprobe pair.
#[derive(Debug)]
pub struct MediaProcessor {
    pub(super) ffmpeg: PathBuf,
    pub(super) ffprobe: PathBuf,
}
impl MediaProcessor {
    /// Resolves the executable pair from PATH and checks its capabilities.
    pub async fn system() -> Result<Self, MediaError> {
        Self::create(None, None).await
    }

    /// Verifies two explicit tools without falling back to PATH.
    pub async fn with_tools(
        ffmpeg: impl AsRef<Path>,
        ffprobe: impl AsRef<Path>,
    ) -> Result<Self, MediaError> {
        Self::create(
            Some(ffmpeg.as_ref().to_owned()),
            Some(ffprobe.as_ref().to_owned()),
        )
        .await
    }

    /// Verifies the executable pair within an explicitly selected directory.
    pub async fn from_directory(directory: impl AsRef<Path>) -> Result<Self, MediaError> {
        let path = |tool: Tool| {
            directory
                .as_ref()
                .join(format!("{}{}", tool.name(), std::env::consts::EXE_SUFFIX))
        };
        Self::with_tools(path(Tool::Ffmpeg), path(Tool::Ffprobe)).await
    }

    async fn create(ffmpeg: Option<PathBuf>, ffprobe: Option<PathBuf>) -> Result<Self, MediaError> {
        let client = Self::with_pair(
            resolve(Tool::Ffmpeg, ffmpeg).await?,
            resolve(Tool::Ffprobe, ffprobe).await?,
        );
        tools::check(&client).await?;
        Ok(client)
    }

    pub(super) fn with_pair(ffmpeg: PathBuf, ffprobe: PathBuf) -> Self {
        Self { ffmpeg, ffprobe }
    }
    /// Executes the request once and returns its verified output or diagnostic.
    pub async fn execute<R: Request>(&self, request: R) -> Result<R::Output, MediaError>
    where
        Self: Execute<R>,
    {
        Execute::execute(self, request).await
    }
}
impl Tool {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Ffmpeg => "ffmpeg",
            Self::Ffprobe => "ffprobe",
        }
    }
}
/// Resolves paths once so later PATH changes cannot redirect an established client.
pub(super) async fn resolve(tool: Tool, explicit: Option<PathBuf>) -> Result<PathBuf, MediaError> {
    let system = explicit.is_none();
    let candidates = match explicit {
        Some(path) => vec![path],
        None => std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .map(|dir| dir.join(format!("{}{}", tool.name(), std::env::consts::EXE_SUFFIX)))
            .collect(),
    };
    tokio::task::spawn_blocking(move || find_tool(tool, candidates, system))
        .await
        .map_err(|error| io_error("create", Stage::Discovery, std::io::Error::other(error)))?
}

/// Search PATH in order using the caller's execute permissions. Explicit paths remain authoritative.
fn find_tool(tool: Tool, candidates: Vec<PathBuf>, system: bool) -> Result<PathBuf, MediaError> {
    use std::io::ErrorKind;
    for path in candidates {
        match executable_candidate(&path, system) {
            Ok(Some(path)) => return Ok(path),
            Ok(None) => continue,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e)
                if system
                    && matches!(
                        e.kind(),
                        ErrorKind::NotADirectory | ErrorKind::PermissionDenied
                    ) =>
            {
                continue;
            }
            Err(e) => return Err(io_error("create", Stage::Discovery, e)),
        }
    }
    let mut d = Diagnostic::new(Stage::Discovery, Issue::MissingTool);
    d.tool = Some(tool);
    Err(d.error(
        "create",
        format!(
            "Install {} or select its executable with with_tools",
            tool.name()
        ),
    ))
}
/// Follow symlinks and check executable access for system candidates before selecting the path.
fn executable_candidate(path: &Path, system: bool) -> std::io::Result<Option<PathBuf>> {
    if !std::fs::metadata(path)?.is_file() {
        return Ok(None);
    }
    #[cfg(unix)]
    if system {
        use rustix::fs::{Access, AtFlags, CWD, accessat};
        accessat(CWD, path, Access::EXEC_OK, AtFlags::EACCESS)?;
    }
    #[cfg(not(unix))]
    let _ = system;
    std::fs::canonicalize(path).map(Some)
}

#[cfg(all(test, unix))]
#[path = "tests/processor.rs"]
mod tests;
