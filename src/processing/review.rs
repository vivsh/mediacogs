//! Frame selection and bounded contact sheets.
use super::{client::private, diagnostic::io_error, image::invalid, tools::Runner, *};
use crate::{Canvas, MediaError};
use std::path::Path;
/// Extract a sorted list of normalized frames into a new directory, starting at 000000.png.
#[derive(Debug)]
pub struct ExtractFrames<'a> {
    /// Local footage.
    pub(super) input: &'a Path,
    /// Sorted unique positions.
    pub(super) frames: &'a [u32],
    /// Positive normalized cadence.
    pub(super) fps: u32,
    /// Directory that must not exist.
    pub(super) directory: &'a Path,
}
impl<'a> ExtractFrames<'a> {
    /// Returns the requested input.
    pub fn input(&self) -> &'a Path {
        self.input
    }
    /// Returns the requested frames.
    pub fn frames(&self) -> &'a [u32] {
        self.frames
    }
    /// Returns the requested fps.
    pub fn get_fps(&self) -> u32 {
        self.fps
    }
    /// Returns the requested directory.
    pub fn directory(&self) -> &'a Path {
        self.directory
    }

    /// Select zero-based positions at 24 fps by default.
    pub fn new(input: &'a Path, frames: &'a [u32], directory: &'a Path) -> Self {
        Self {
            input,
            frames,
            directory,
            fps: 24,
        }
    }
    /// Specify the cadence for interpreting indices.
    #[must_use]
    pub fn fps(mut self, fps: u32) -> Self {
        self.fps = fps;
        self
    }
}
pub(super) fn budget(op: &'static str, count: u64, canvas: Canvas) -> Result<(), MediaError> {
    if count == 0
        || count > 4096
        || count
            .saturating_mul(canvas.width as u64)
            .saturating_mul(canvas.height as u64)
            > 512 * 1024 * 1024
    {
        return Err(invalid(
            op,
            "PNG sequence requires 1–4096 images and at most 512 megapixels total",
        ));
    }
    Ok(())
}
pub(super) async fn verify(
    op: &'static str,
    path: &Path,
    n: u64,
    canvas: Canvas,
) -> Result<(), MediaError> {
    let io = |e| io_error(op, Stage::Verification, e);
    let mut files = tokio::fs::read_dir(path).await.map_err(io)?;
    let mut actual = 0;
    while files.next_entry().await.map_err(io)?.is_some() {
        actual += 1
    }
    if actual != n {
        return Err(Diagnostic::new(
            Stage::Verification,
            Issue::FrameCountMismatch {
                expected: n,
                actual,
            },
        )
        .error(op, "sequence length mismatch"));
    }
    for i in 0..n {
        still_codec::verify_file(
            op,
            &path.join(format!("{i:06}.png")),
            ::image::ImageFormat::Png,
            (canvas.width, canvas.height),
        )
        .await
        .map_err(|e| e.with_local_input_index(i as usize))?
    }
    Ok(())
}
// Limit evaluation depth even at the maximum extraction size.
fn select(indices: &[impl std::fmt::Display]) -> String {
    if indices.is_empty() {
        return "0".into();
    }
    if let [frame] = indices {
        return format!("eq(n,{frame})");
    }
    let mid = indices.len() / 2;
    format!("({}+{})", select(&indices[..mid]), select(&indices[mid..]))
}
impl private::Sealed for ExtractFrames<'_> {}
impl Request for ExtractFrames<'_> {
    type Output = ();
    const OPERATION: &'static str = "extract_frames";
}
impl Execute<ExtractFrames<'_>> for MediaProcessor {
    async fn execute(&self, r: ExtractFrames<'_>) -> Result<(), MediaError> {
        async {
            let op = ExtractFrames::OPERATION;
            if r.frames.is_empty()
                || r.frames.windows(2).any(|p| p[0] >= p[1])
                || r.fps == 0
                || r.fps > i32::MAX as u32
            {
                return Err(invalid(
                    op,
                    "expected sorted unique frames and a positive cadence",
                ));
            }
            let (w, h) = super::video_composition::display_size(self, r.input, op).await?;
            let canvas = Canvas::new(w, h);
            let n = r.frames.len() as u64;
            budget(op, n, canvas)?;
            publish::publish(op, r.directory, true, async |dir| {
                let mut cmd = tools::command(Tool::Ffmpeg);
                tools::input(&mut cmd, tools::VIDEO, r.input, op)?;
                let select = select(r.frames);
                cmd.current_dir(dir).args([
                    "-map",
                    "0:V:0",
                    "-vf",
                    &format!("setpts=PTS-STARTPTS,fps={},select='{select}'", r.fps),
                    "-fps_mode",
                    "passthrough",
                    "-frames:v",
                    &n.to_string(),
                    "-start_number",
                    "0",
                    "-c:v",
                    "png",
                    "-f",
                    "image2",
                    "%06d.png",
                ]);
                self.run(op, Stage::Render, Tool::Ffmpeg, cmd, 0).await?;
                verify(op, dir, n, canvas).await
            })
            .await
        }
        .await
        .map_err(MediaError::before_publication)
    }
}
/// Evenly sample a picture stream including its first and last decoded frames.
#[derive(Debug)]
pub struct ContactSheet<'a> {
    /// Source video.
    pub(super) input: &'a Path,
    /// New file or buffer replaced after verification.
    pub(super) output: ImageOutput<'a>,
    /// Columns and rows in reading order.
    pub(super) grid: (u16, u16),
    /// Exact still extent.
    pub(super) canvas: Canvas,
    /// Output format.
    pub(super) encoding: ImageEncoding,
}
impl<'a> ContactSheet<'a> {
    /// Returns the requested input.
    pub fn input(&self) -> &'a Path {
        self.input
    }
    /// Returns the requested output.
    pub fn output(&self) -> &ImageOutput<'a> {
        &self.output
    }
    #[cfg(feature = "testing")]
    pub(crate) fn into_output(self) -> ImageOutput<'a> {
        self.output
    }
    /// Returns the requested grid.
    pub fn get_grid(&self) -> (u16, u16) {
        self.grid
    }
    /// Returns the requested canvas.
    pub fn get_canvas(&self) -> Canvas {
        self.canvas
    }
    /// Returns the requested encoding.
    pub fn get_encoding(&self) -> ImageEncoding {
        self.encoding
    }

    /// Default to 4 by 3 cells on a 1280 by 720 canvas.
    pub fn new(input: &'a Path, output: impl Into<ImageOutput<'a>>) -> Self {
        Self {
            input,
            output: output.into(),
            grid: (4, 3),
            canvas: Canvas::new(1280, 720),
            encoding: ImageEncoding::Png,
        }
    }
    /// Choose columns and rows, at most 256 cells.
    #[must_use]
    pub fn grid(mut self, x: u16, y: u16) -> Self {
        self.grid = (x, y);
        self
    }
    /// Set exact dimensions. Remainder pixels form a right or bottom margin.
    #[must_use]
    pub fn canvas(mut self, c: Canvas) -> Self {
        self.canvas = c;
        self
    }
    /// Set the still encoding.
    #[must_use]
    pub fn encoding(mut self, e: ImageEncoding) -> Self {
        self.encoding = e;
        self
    }
}
impl private::Sealed for ContactSheet<'_> {}
impl Request for ContactSheet<'_> {
    type Output = ();
    const OPERATION: &'static str = "contact_sheet";
}
impl Execute<ContactSheet<'_>> for MediaProcessor {
    async fn execute(&self, r: ContactSheet<'_>) -> Result<(), MediaError> {
        async {
        let op = ContactSheet::OPERATION;
        still::validate_encoding(op, r.encoding)?;
        let (w, h) = image::still_size(r.canvas, op)?;
        let (cols, rows) = (u32::from(r.grid.0), u32::from(r.grid.1));
        let cells = cols * rows;
        if !(1..=256).contains(&cells) || cols > w || rows > h {
            return Err(invalid(op, "invalid sheet grid"));
        }
        let n = video_edits::count_filtered(self, op, r.input, "null", None).await?;
        let indices: Vec<_> = (0..cells)
            .map(|i| (n - 1) as u128 * i as u128 / u128::from((cells - 1).max(1)))
            .collect();
        let mut unique = indices.clone();
        unique.dedup();
        let (cw, ch) = (w / cols, h / rows);
        let mut cmd = tools::command(Tool::Ffmpeg);
        tools::input(&mut cmd, tools::VIDEO, r.input, op)?;
        let select = select(&unique);
        let graph = format!(
            "select='{select}',format=rgba,scale={cw}:{ch}:force_original_aspect_ratio=decrease:reset_sar=1,pad={cw}:{ch}:(ow-iw)/2:(oh-ih)/2:color=black@0"
        );
        cmd.args([
            "-map",
            "0:V:0",
            "-vf",
            &graph,
            "-fps_mode",
            "passthrough",
            "-pix_fmt",
            "rgba",
            "-f",
            "rawvideo",
            "-",
        ]);
        let tile = (cw * ch * 4) as usize;
        let bytes = self
            .run(op, Stage::Render, Tool::Ffmpeg, cmd, tile * unique.len())
            .await?;
        if bytes.len() != tile * unique.len() {
            return Err(invalid(op, "decoded contact sheet frame count changed"));
        }
        let pixels = still_codec::blocking(op, Stage::Render, None, move || {
            let mut output = ::image::RgbaImage::new(w, h);
            let mut id = 0;
            for (i, index) in indices.into_iter().enumerate() {
                if unique[id] != index {
                    id += 1
                }
                let x = i as u32 % cols * cw;
                let y = i as u32 / cols * ch;
                for row in 0..ch {
                    let dst = (((y + row) * w + x) * 4) as usize;
                    let src = id * tile + (row * cw * 4) as usize;
                    output.as_mut()[dst..dst + cw as usize * 4]
                        .copy_from_slice(&bytes[src..src + cw as usize * 4]);
                }
            }
            Ok(output)
        })
        .await?;
        still::publish(op, r.output, r.encoding, pixels, (w, h)).await
        }.await.map_err(MediaError::before_publication)
    }
}
