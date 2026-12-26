//! Caller-owned prerecorded outputs. A failed load cannot replace a buffer.
use super::engine::mismatch;
use crate::{
    MediaError,
    processing::{ImageOutput, Stage, io_error, publish_fixture},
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
    pub(super) async fn publish(
        self,
        op: &'static str,
        output: ImageOutput<'_>,
    ) -> Result<(), MediaError> {
        let io = |err| io_error(op, Stage::Render, err);
        match output {
            ImageOutput::File(path) => {
                publish_fixture(op, path, async |staged| {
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
                *output = self.read(op).await?;
                Ok(())
            }
        }
    }

    pub(super) async fn read(self, op: &'static str) -> Result<Vec<u8>, MediaError> {
        let bytes = match self {
            Self::File(source) => tokio::fs::read(source)
                .await
                .map_err(|e| io_error(op, Stage::Render, e))?,
            Self::Bytes(bytes) => bytes,
        };
        if bytes.is_empty() {
            return Err(mismatch("mock fixture must be nonempty"));
        }
        Ok(bytes)
    }
}
