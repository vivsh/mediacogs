//! Output profiles keep container, encoder and pixel format consistent.
use super::{diagnostic::io_error, image::invalid, render_video::OP, tools::Runner, *};
use crate::{Canvas, MediaError};
use std::{path::Path, process::Command};
/// CPU encoding tradeoff for H.264 and HEVC.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Preset {
    /// Faster encoding.
    Fast,
    /// Balanced.
    #[default]
    Medium,
    /// More compression work.
    Slow,
}
/// Explicit file delivery profile. The filename does not choose the format.
///
/// Use `Video::png_sequence` for a numbered image directory.
///
/// ```compile_fail
/// use mediacogs::{Video, video::VideoEncoding};
/// let video = Video::new();
/// let request = video.file("frames", VideoEncoding::PngSequence);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum VideoEncoding {
    /// H.264 MP4 with optional AAC.
    H264 {
        /// Quality from 0 through 51.
        crf: u8,
        /// Encoder preset.
        preset: Preset,
    },
    /// HEVC MP4 with optional AAC.
    H265 {
        /// Quality from 0 through 51.
        crf: u8,
        /// Encoder preset.
        preset: Preset,
    },
    /// VP9 WebM with optional Opus.
    Vp9 {
        /// Quality from 0 through 63.
        crf: u8,
        /// Preserve transparency through the composition.
        alpha: bool,
    },
    /// Apple ProRes MOV with PCM audio, 422 HQ or 4444.
    ProRes {
        /// Choose 4444 with transparency.
        alpha: bool,
    },
    /// Silent looping GIF with exact centisecond cadence.
    Gif,
    /// Silent looping WebP with exact millisecond cadence.
    AnimatedWebP,
}
impl Default for VideoEncoding {
    fn default() -> Self {
        Self::H264 {
            crf: 23,
            preset: Preset::Medium,
        }
    }
}
impl VideoEncoding {
    pub(super) fn alpha(self) -> bool {
        matches!(
            self,
            Self::Vp9 { alpha: true, .. } | Self::ProRes { alpha: true } | Self::AnimatedWebP
        )
    }
    fn profile(self) -> (&'static str, &'static str, &'static str, &'static str) {
        match self {
            Self::H264 { .. } => ("libx264", "yuv420p", "mp4", "aac"),
            Self::H265 { .. } => ("libx265", "yuv420p", "mp4", "aac"),
            Self::Vp9 { alpha, .. } => (
                "libvpx-vp9",
                if alpha { "yuva420p" } else { "yuv420p" },
                "webm",
                "libopus",
            ),
            Self::ProRes { alpha } => (
                "prores_ks",
                if alpha { "yuva444p10le" } else { "yuv422p10le" },
                "mov",
                "pcm_s24le",
            ),
            Self::Gif => ("gif", "rgb8", "gif", ""),
            Self::AnimatedWebP => ("libwebp_anim", "yuva420p", "webp", ""),
        }
    }
    fn validate(self, fps: u32) -> Result<(), MediaError> {
        match self {
            Self::H264 { crf, .. } | Self::H265 { crf, .. } if crf > 51 => {
                return Err(invalid(OP, "CRF must fit 0 through 51"));
            }
            Self::Vp9 { crf, .. } if crf > 63 => return Err(invalid(OP, "VP9 CRF exceeds 63")),
            Self::Gif if 100 % fps != 0 || fps > 50 => {
                return Err(invalid(
                    OP,
                    "GIF requires exact intervals of at least two centiseconds",
                ));
            }
            Self::AnimatedWebP if 1000 % fps != 0 => {
                return Err(invalid(
                    OP,
                    "WebP requires whole millisecond frame intervals",
                ));
            }
            _ => {}
        }
        Ok(())
    }
    pub(super) async fn finish(
        self,
        r: &impl Runner,
        mut cmd: Command,
        path: &Path,
        canvas: Canvas,
        (frames, fps): (Option<u64>, u32),
        tracks: (bool, usize, Option<&AudioMix<'_>>),
    ) -> Result<(), MediaError> {
        let (audio, subtitles, mix) = tracks;
        let (encoder, pix, mux, sound) = self.profile();
        if audio && sound.is_empty() {
            return Err(invalid(
                OP,
                "silence the export before using an image format",
            ));
        }
        cmd.args(["-c:v", encoder, "-pix_fmt", pix, "-fps_mode", "passthrough"]);
        match self {
            Self::H264 { crf, preset } | Self::H265 { crf, preset } => {
                if self != Self::default() {
                    cmd.args([
                        "-crf",
                        &crf.to_string(),
                        "-preset",
                        match preset {
                            Preset::Fast => "fast",
                            Preset::Medium => "medium",
                            Preset::Slow => "slow",
                        },
                    ]);
                }
                if encoder == "libx265" {
                    cmd.args(["-x265-params", "log-level=error", "-tag:v", "hvc1"]);
                }
            }
            Self::ProRes { alpha } => {
                cmd.args(["-profile:v", if alpha { "4" } else { "3" }]);
            }
            Self::Vp9 { crf, .. } => {
                cmd.args(["-crf", &crf.to_string(), "-b:v", "0", "-auto-alt-ref", "0"]);
            }
            Self::Gif | Self::AnimatedWebP => {
                cmd.args(["-loop", "0"]);
            }
        }
        if audio {
            cmd.args(["-map", "[soundtrack]", "-c:a", sound]);
        } else {
            cmd.arg("-an");
        }
        if matches!(self, Self::H264 { .. }) && subtitles == 0 {
            let profile = if audio {
                MediaProfile::Mp4H264Aac
            } else {
                MediaProfile::Video
            };
            let info = video::finish(r, OP, cmd, path, profile, mix).await?;
            probe::verify_size(&info, OP, canvas)?;
            if let Some(n) = frames {
                video::check_count(&info, OP, n)?
            }
            return Ok(());
        }
        if mux == "mp4" {
            cmd.args(["-movflags", "+faststart"]);
        }
        cmd.args(["-f", mux]).arg(path);
        render_audio::encode(r, OP, cmd, mix).await?;
        if self == Self::AnimatedWebP {
            return verify_webp(
                path,
                canvas,
                frames.ok_or_else(|| invalid(OP, "missing animation duration"))?,
                fps,
            )
            .await;
        }
        self.verify(r, path, canvas, frames, (audio, subtitles))
            .await
    }
    async fn verify(
        self,
        r: &impl Runner,
        path: &Path,
        canvas: Canvas,
        frames: Option<u64>,
        (audio, subs): (bool, usize),
    ) -> Result<(), MediaError> {
        let (codec, formats) = match self {
            Self::H264 { .. } => ("h264", "mov"),
            Self::H265 { .. } => ("hevc", "mov"),
            Self::ProRes { .. } => ("prores", "mov"),
            Self::Vp9 { .. } => ("vp9", "matroska,webm"),
            Self::Gif => ("gif", "gif"),
            Self::AnimatedWebP => {
                return Err(invalid(OP, "expected a video stream"));
            }
        };
        let (info, _) = probe::read(r, path, OP, formats, false).await?;
        let p = info
            .picture()
            .ok_or_else(|| probe::bad(OP, "missing picture stream"))?;
        if p.codec != codec
            || p.canvas != Some(canvas)
            || info.audio().is_some() != audio
            || info.audio().is_some_and(|stream| {
                stream.codec
                    != match self {
                        Self::Vp9 { .. } => "opus",
                        Self::ProRes { .. } => "pcm_s24le",
                        _ => "aac",
                    }
            })
            || info.streams.len() != 1 + usize::from(audio) + subs
        {
            return Err(Diagnostic::new(Stage::Verification, Issue::InvalidMedia)
                .error(OP, "unexpected export geometry, streams or codec"));
        }
        let mut cmd = tools::command(Tool::Ffmpeg);
        cmd.args(["-nostats", "-stats_period", "3600", "-progress", "pipe:1"]);
        if matches!(self, Self::Vp9 { alpha: true, .. }) {
            tools::vp9_alpha_decoder(&mut cmd);
        }
        tools::input(&mut cmd, formats, path, OP)?;
        cmd.args(["-map", "0:V:0", "-map", "0:a:0?"]);
        if self.alpha() {
            cmd.args(["-vf", "alphaextract"]);
        }
        cmd.args(["-fps_mode", "passthrough", "-f", "null", "-"]);
        let data = r
            .run(OP, Stage::Verification, Tool::Ffmpeg, cmd, 16384)
            .await?;
        let n = tools::progress_value(&data, OP, "frame=")?;
        if let Some(expected) = frames
            && n != expected
        {
            return Err(Diagnostic::new(
                Stage::Verification,
                Issue::FrameCountMismatch {
                    expected,
                    actual: n,
                },
            )
            .error(OP, "decoded export duration mismatch"));
        }
        Ok(())
    }
}
impl VideoOutput<'_> {
    /// Checks delivery restrictions before probing any source.
    pub(super) async fn validate(
        self,
        r: &impl Runner,
        request: &RenderVideo<'_>,
    ) -> Result<(), MediaError> {
        let plan = request.video;
        if let Some(encoding) = self.encoding() {
            encoding.validate(plan.fps)?;
        }
        if self.alpha()
            && (!plan.effects.is_empty()
                || plan.has_transitions()
                || plan.layers.iter().any(|l| l.blend != Blend::Normal))
        {
            return Err(invalid(
                OP,
                "transparent exports require straight cuts, normal blending and no final effects",
            ));
        }
        let (encoder, _, mux, sound) = self
            .encoding()
            .map_or(("png", "rgba", "image2", ""), VideoEncoding::profile);
        if sound.is_empty()
            && (!plan.subtitles.is_empty()
                || request.soundtrack().is_some()
                || matches!(request.primary_audio(), ClipAudio::Replace(_)))
        {
            return Err(invalid(
                OP,
                "image formats do not support audio or selectable subtitles",
            ));
        }
        if !matches!(self.encoding(), Some(VideoEncoding::H264 { .. })) {
            tools::check_list(r, OP, Tool::Ffmpeg, "-encoders", &[encoder]).await?;
            tools::check_list(r, OP, Tool::Ffmpeg, "-muxers", &[mux]).await?;
        }
        Ok(())
    }

    /// Writes and verifies the selected file or PNG sequence inside staging.
    pub(super) async fn finish(
        self,
        r: &impl Runner,
        mut cmd: Command,
        path: &Path,
        canvas: Canvas,
        clock: (Option<u64>, u32),
        tracks: (bool, usize, Option<&AudioMix<'_>>),
    ) -> Result<(), MediaError> {
        if let Some(encoding) = self.encoding() {
            return encoding.finish(r, cmd, path, canvas, clock, tracks).await;
        }
        if tracks.0 {
            return Err(invalid(
                OP,
                "silence the export before using an image format",
            ));
        }
        let frames = clock.0;
        cmd.args([
            "-c:v",
            "png",
            "-pix_fmt",
            "rgba",
            "-fps_mode",
            "passthrough",
        ]);
        let n = frames.ok_or_else(|| invalid(OP, "missing sequence duration"))?;
        review::budget(OP, n, canvas)?;
        cmd.current_dir(
            path.parent()
                .ok_or_else(|| invalid(OP, "missing staging parent"))?,
        )
        .args([
            "-an",
            "-start_number",
            "0",
            "-f",
            "image2",
            "result/%06d.png",
        ]);
        r.run(OP, Stage::Render, Tool::Ffmpeg, cmd, 0).await?;
        return review::verify(OP, path, n, canvas).await;
    }
}

/// Input paths are generated internally. Never interpolate caller text in filter expressions.
pub(super) fn validate_subtitle_tracks(tracks: &[SubtitleTrack<'_>]) -> Result<(), MediaError> {
    if tracks.len() > 16 {
        return Err(invalid(OP, "at most sixteen subtitle streams"));
    }
    for (index, track) in tracks.iter().enumerate() {
        let location = crate::error::InputLocation::SubtitleTrack(index);
        let language = track.language();
        if language.len() != 3 || !language.bytes().all(|byte| byte.is_ascii_lowercase()) {
            return Err(
                invalid(OP, "expected a lowercase three-letter language").at_input(location)
            );
        }
        SubtitleFormat::validate_cues(track.cues()).map_err(|cause| {
            invalid(OP, "invalid selectable subtitle track")
                .at_input(location)
                .with_source(cause)
        })?;
    }
    Ok(())
}

pub(super) async fn subtitles(
    cmd: &mut Command,
    tracks: &[SubtitleTrack<'_>],
    path: &Path,
    clock: (u64, u32),
    encoding: Option<VideoEncoding>,
) -> Result<(), MediaError> {
    if tracks.is_empty() {
        return Ok(());
    }
    let first = cmd.get_args().filter(|v| *v == "-i").count();
    for (i, track) in tracks.iter().enumerate() {
        let locate =
            |error: MediaError| error.at_input(crate::error::InputLocation::SubtitleTrack(i));
        let cues = track.cues();
        if cues.last().is_some_and(|cue| {
            cue.time.end.as_nanos() * u128::from(clock.1) > u128::from(clock.0) * 1_000_000_000
        }) {
            return Err(locate(invalid(
                OP,
                "selectable subtitle track exceeds the picture",
            )));
        }
        let srt = SubtitleFormat::Srt
            .encode_validated(cues)
            .map_err(|cause| {
                locate(invalid(OP, "cannot encode selectable subtitle track")).with_source(cause)
            })?;
        let file = path.with_file_name(format!("subtitle{i}.srt"));
        tokio::fs::write(&file, srt)
            .await
            .map_err(|e| locate(io_error(OP, Stage::Render, e)))?;
        tools::input(cmd, "srt", &file, OP).map_err(locate)?;
    }
    for (i, track) in tracks.iter().enumerate() {
        let lang = track.language();
        cmd.args([
            "-map",
            &format!("{}:s:0", first + i),
            &format!("-metadata:s:s:{i}"),
            &format!("language={lang}"),
        ]);
    }
    cmd.args([
        "-c:s",
        if matches!(encoding, Some(VideoEncoding::Vp9 { .. })) {
            "webvtt"
        } else {
            "mov_text"
        },
    ]);
    Ok(())
}

/// FFmpeg builds can encode animated WebP but only decode its first frame.
/// Check the actual animation using the native decoder one frame at a time.
/// WebP may coalesce identical frames into one delay.
async fn verify_webp(path: &Path, canvas: Canvas, count: u64, fps: u32) -> Result<(), MediaError> {
    use ::image::{AnimationDecoder, ImageDecoder, codecs::webp::WebPDecoder, metadata::LoopCount};
    let path = path.to_owned();
    let valid = still_codec::blocking(OP, Stage::Verification, None, move || {
        let decoder = WebPDecoder::new(std::io::BufReader::new(std::fs::File::open(path)?))?;
        if decoder.dimensions() != (canvas.width, canvas.height) {
            return Ok(false);
        }
        if !decoder.has_animation() {
            ::image::DynamicImage::from_decoder(decoder)?;
            return Ok(count == 1);
        }
        if !matches!(decoder.loop_count(), LoopCount::Infinite) {
            return Ok(false);
        }
        let mut total = 0u64;
        for frame in decoder.into_frames() {
            let (ms, den) = frame?.delay().numer_denom_ms();
            let step = u64::from(den) * u64::from(1000 / fps);
            if ms == 0 || !u64::from(ms).is_multiple_of(step) {
                return Ok(false);
            }
            total += u64::from(ms) / step;
            if total > count {
                return Ok(false);
            }
        }
        Ok(total == count)
    })
    .await?;
    if !valid {
        return Err(Diagnostic::new(Stage::Verification, Issue::InvalidMedia)
            .error(OP, "unexpected WebP geometry, repeat count or frame delays"));
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/encoding.rs"]
mod tests;
