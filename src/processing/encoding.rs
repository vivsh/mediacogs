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
/// Explicit delivery profile. The filename does not choose the format.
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
    /// Silent numbered RGBA PNGs in a new directory.
    PngSequence,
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
            Self::Vp9 { alpha: true, .. }
                | Self::ProRes { alpha: true }
                | Self::PngSequence
                | Self::AnimatedWebP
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
            Self::PngSequence => ("png", "rgba", "image2", ""),
        }
    }
    pub(super) async fn validate(
        self,
        r: &impl Runner,
        req: &RenderVideo<'_>,
    ) -> Result<(), MediaError> {
        let (encoder, _, mux, _) = self.profile();
        match self {
            Self::H264 { crf, .. } | Self::H265 { crf, .. } if crf > 51 => {
                return Err(invalid(OP, "CRF must fit 0 through 51"));
            }
            Self::Vp9 { crf, .. } if crf > 63 => return Err(invalid(OP, "VP9 CRF exceeds 63")),
            Self::Gif if 100 % req.fps != 0 || req.fps > 50 => {
                return Err(invalid(
                    OP,
                    "GIF requires exact intervals of at least two centiseconds",
                ));
            }
            Self::AnimatedWebP if 1000 % req.fps != 0 => {
                return Err(invalid(
                    OP,
                    "WebP requires whole millisecond frame intervals",
                ));
            }
            _ => {}
        }
        if self.alpha()
            && (!req.effects.is_empty()
                || !req.transitions.is_empty()
                || req.layers.iter().any(|l| l.blend != Blend::Normal))
        {
            return Err(invalid(
                OP,
                "transparent exports require straight cuts, normal blending and no final effects",
            ));
        }
        if self.profile().3.is_empty()
            && (!req.subtitles.is_empty()
                || req.audio_mix.is_some()
                || matches!(req.audio, VideoAudio::Replace(_)))
        {
            return Err(invalid(
                OP,
                "image formats do not support audio or selectable subtitles",
            ));
        }
        if !matches!(self, Self::H264 { .. }) {
            tools::check_list(r, OP, Tool::Ffmpeg, "-encoders", &[encoder]).await?;
            tools::check_list(r, OP, Tool::Ffmpeg, "-muxers", &[mux]).await?;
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
                "choose VideoAudio::Silent for image-only output",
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
            Self::PngSequence => {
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
                r.run(OP, LocalStage::Render, Tool::Ffmpeg, cmd, 0).await?;
                return review::verify(OP, path, n, canvas).await;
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
            video::finish(r, OP, cmd, path, profile, mix).await?;
            probe::verify_size(r, OP, path, canvas).await?;
            if let Some(n) = frames {
                video::check_count(r, OP, path, n).await?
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
            Self::AnimatedWebP | Self::PngSequence => {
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
            return Err(LocalMediaDiagnostic::new(
                LocalStage::Verification,
                LocalIssue::InvalidMedia,
            )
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
            .run(OP, LocalStage::Verification, Tool::Ffmpeg, cmd, 16384)
            .await?;
        let n = tools::progress_value(&data, OP, "frame=")?;
        if let Some(expected) = frames
            && n != expected
        {
            return Err(LocalMediaDiagnostic::new(
                LocalStage::Verification,
                LocalIssue::FrameCountMismatch {
                    expected,
                    actual: n,
                },
            )
            .error(OP, "decoded export duration mismatch"));
        }
        Ok(())
    }
}
/// Input paths are generated internally. Never interpolate caller text in filter expressions.
pub(super) async fn subtitles(
    cmd: &mut Command,
    tracks: &[(&str, &[TimedCue])],
    path: &Path,
    clock: (u64, u32),
    encoding: VideoEncoding,
) -> Result<(), MediaError> {
    if tracks.is_empty() {
        return Ok(());
    }
    if tracks.len() > 16 {
        return Err(invalid(OP, "at most sixteen subtitle streams"));
    }
    let first = cmd.get_args().filter(|v| *v == "-i").count();
    for (i, (language, cues)) in tracks.iter().enumerate() {
        if language.len() != 3
            || !language.bytes().all(|x| x.is_ascii_lowercase())
            || cues.last().is_none_or(|c| {
                c.time.end.as_nanos() * clock.1 as u128 > clock.0 as u128 * 1_000_000_000
            })
        {
            return Err(invalid(
                OP,
                "expected three-letter language and cues within picture",
            ));
        }
        let srt = SubtitleFormat::Srt.encode(cues)?;
        let file = path.with_file_name(format!("subtitle{i}.srt"));
        tokio::fs::write(&file, srt)
            .await
            .map_err(|e| io_error(OP, LocalStage::Render, e))?;
        tools::input(cmd, "srt", &file, OP)?;
    }
    for (i, (lang, _)) in tracks.iter().enumerate() {
        cmd.args([
            "-map",
            &format!("{}:s:0", first + i),
            &format!("-metadata:s:s:{i}"),
            &format!("language={lang}"),
        ]);
    }
    cmd.args([
        "-c:s",
        if matches!(encoding, VideoEncoding::Vp9 { .. }) {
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
    let valid = still_codec::blocking(OP, LocalStage::Verification, None, move || {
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
        return Err(
            LocalMediaDiagnostic::new(LocalStage::Verification, LocalIssue::InvalidMedia)
                .error(OP, "unexpected WebP geometry, repeat count or frame delays"),
        );
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/encoding.rs"]
mod tests;
