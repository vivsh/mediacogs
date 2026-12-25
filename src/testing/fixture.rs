//! Caller-owned prerecorded outputs. A failed load cannot replace a buffer.
use super::engine::mismatch;
use crate::{
    ImageOutput, LocalStage, MediaError,
    processing::{io_error, publish_fixture},
};
use std::path::PathBuf;

/// Encoded fixture for a file or buffer operation.
#[derive(Clone, Debug)]
pub enum Fixture {
    /// A path read when the step is executed.
    File(PathBuf),
    /// Nonempty bytes moved into the destination on success.
    Bytes(Vec<u8>),
}
impl Fixture {
    /// Borrow no handles and defer opening the file to execution.
    pub fn file(path: impl Into<PathBuf>) -> Self {
        Self::File(path.into())
    }
    /// Own an encoded output.
    pub fn bytes(value: impl Into<Vec<u8>>) -> Self {
        Self::Bytes(value.into())
    }
    pub(super) async fn publish(self, output: ImageOutput<'_>) -> Result<(), MediaError> {
        let io = |err| io_error("mock_fixture", LocalStage::Render, err);
        match output {
            ImageOutput::File(path) => {
                publish_fixture("mock_fixture", path, async |staged| {
                    match self {
                        Self::File(source) => {
                            tokio::fs::copy(source, staged).await.map_err(io)?;
                        }
                        Self::Bytes(bytes) => tokio::fs::write(staged, bytes).await.map_err(io)?,
                    }
                    Ok(())
                })
                .await
            }
            ImageOutput::Buffer(output) => {
                let bytes = match self {
                    Self::File(source) => tokio::fs::read(source).await.map_err(io)?,
                    Self::Bytes(bytes) => bytes,
                };
                if bytes.is_empty() {
                    return Err(mismatch("mock fixture must be nonempty"));
                }
                *output = bytes;
                Ok(())
            }
        }
    }
}
