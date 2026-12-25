use super::{
    Framing,
    diagnostic::*,
    image::{contain_scale, size},
    probe::{self, MediaProfile},
    tools::Runner,
};
use crate::{Canvas, MediaError};
use std::{path::Path, process::Command};
pub(super) fn fit(
    canvas: Canvas,
    framing: Framing,
    op: &'static str,
) -> Result<String, MediaError> {
    let (w, h) = size(canvas, true, op)?;
    Ok(match framing {
        Framing::Contain => {
            let scale = contain_scale(&w.to_string(), &h.to_string(), 2);
            format!("{scale},pad={w}:{h}:(ow-iw)/2:(oh-ih)/2")
        }
        Framing::Cover => format!(
            "crop=w='max(1,min(iw,ih*{w}/{h}/sar))':h='max(1,min(ih,iw*sar*{h}/{w}))':exact=1,scale={w}:{h},setsar=1"
        ),
    })
}
/// Encode or remux into explicit MP4 format and decode the primary stream before publication.
pub(super) async fn finish(
    r: &impl Runner,
    op: &'static str,
    mut cmd: Command,
    path: &Path,
    profile: MediaProfile,
) -> Result<(), MediaError> {
    cmd.args(["-movflags", "+faststart", "-f", "mp4"]).arg(path);
    r.run(op, LocalStage::Render, Tool::Ffmpeg, cmd, 0).await?;
    probe::verify(r, op, path, profile).await
}
pub(super) async fn check_count(
    r: &impl Runner,
    op: &'static str,
    path: &Path,
    expected: u64,
) -> Result<(), MediaError> {
    let actual = probe::metadata(r, path, op)
        .await?
        .picture()
        .and_then(|s| s.frame_count)
        .ok_or_else(|| probe::bad(op, "output has no frame count"))?;
    if actual != expected {
        return Err(LocalMediaDiagnostic::new(
            LocalStage::Verification,
            LocalIssue::FrameCountMismatch { expected, actual },
        )
        .error(
            op,
            format!("requested {expected} frames; output contains {actual}"),
        ));
    }
    Ok(())
}
