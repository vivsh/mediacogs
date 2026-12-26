#![cfg(feature = "ffmpeg")]

use mediacogs::{
    Anchor, AudioClip, AudioMix, AudioTime, Blend, Canvas, Clip, ClipTiming, Fit, Font, FontStyle,
    Framing, Gradient, ImageProcessor, Layer, LocalIssue, MeasureText, MediaProcessorOptions, Rect,
    RenderImage, RenderText, RenderVideo, Size, TextBox, TextOverflow, Transition, VideoAudio,
};
use std::{io::Cursor, path::Path, process::Command};

fn title_font() -> &'static Path {
    Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/assets/fonts/NotoSans.ttf"
    ))
}

async fn render_text(value: &str, style: TextBox<'_>) -> Vec<u8> {
    let mut png = Vec::new();
    ImageProcessor::new()
        .execute(RenderText::new(style, value, &mut png))
        .await
        .unwrap();
    png
}

#[tokio::test]
async fn text_custom_font_file_and_bytes_match_and_can_be_reused() {
    let font = std::fs::read(title_font()).unwrap();
    let style = TextBox::tight()
        .with_font_size(Size::pixels(42))
        .with_weight(700)
        .with_padding(16, 10)
        .with_outline([5, 10, 40, 255], 2)
        .with_shadow([0, 0, 0, 155], (2, 5), 3);
    let disk = tempfile::tempdir().unwrap();
    let png = disk.path().join("title.png");
    ImageProcessor::new()
        .execute(RenderText::new(
            style.with_font(Font::file(title_font())),
            "A Journey Through Delhi",
            &png,
        ))
        .await
        .unwrap();
    let bytes = render_text(
        "A Journey Through Delhi",
        style.with_font(Font::bytes(&font)),
    )
    .await;
    assert_eq!(std::fs::read(&png).unwrap(), bytes);
    let styled = image::load_from_memory(&bytes).unwrap().to_rgba8();
    assert_eq!(styled[(0, 0)][3], 0);
    assert!(styled.pixels().any(|p| p[3] == 255));
    let mut backdrop = Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(
        styled.width() + 20,
        styled.height() + 20,
        image::Rgba([80, 120, 100, 255]),
    )
    .write_to(&mut backdrop, image::ImageFormat::Png)
    .unwrap();
    let mut out = Vec::new();
    ImageProcessor::new()
        .execute(
            RenderImage::new(backdrop.get_ref(), &mut out).with_layer(
                Layer::image(&png)
                    .at(Anchor::Center)
                    .with_blend(Blend::Screen),
            ),
        )
        .await
        .unwrap();
    let out = image::load_from_memory(&out).unwrap().to_rgba8();
    assert_eq!(out[(0, 0)], image::Rgba([80, 120, 100, 255]));
    assert!(out.pixels().any(|p| *p == image::Rgba([255; 4])));
}

#[tokio::test]
async fn text_wraps_and_shapes_hindi_and_failed_render_preserves_output() {
    let style = TextBox::tight()
        .with_font_size(Size::pixels(42))
        .with_alignment(Anchor::Center);
    let text = "नई दिल्ली • New Delhi\nनमस्ते दुनिया";
    let bare = render_text(text, style).await;
    let wrap = render_text(
        text,
        TextBox::wrapped(165)
            .with_font_size(42)
            .with_alignment(Anchor::Center)
            .with_line_spacing(1.8),
    )
    .await;
    let a = image::load_from_memory(&bare).unwrap();
    let b = image::load_from_memory(&wrap).unwrap();
    assert!(a.width() > b.width() && a.height() < b.height());
    let mut output = vec![1, 2, 3];
    let err = ImageProcessor::new()
        .execute(RenderText::new(
            style.with_font(Font::bytes(b"invalid")),
            text,
            &mut output,
        ))
        .await
        .unwrap_err();
    assert_eq!(err.local_media().unwrap().input_index, Some(0));
    assert_eq!(output, [1, 2, 3]);
    let err = ImageProcessor::new()
        .execute(RenderText::new(
            style.with_font(Font::file(title_font())),
            "Title \u{10330}",
            &mut output,
        ))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("missing a glyph"));
    let err = ImageProcessor::new()
        .execute(RenderText::new(
            style
                .with_font_style(FontStyle::Italic)
                .with_font(Font::file(title_font())),
            "title",
            &mut output,
        ))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("requested weight and style"));
    let err = ImageProcessor::new()
        .execute(RenderText::new(TextBox::fixed(2, 2), "title", &mut output))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("exceeds"));
    assert_eq!(output, [1, 2, 3]);
}

#[tokio::test]
async fn transparent_text_fill_preserves_outline_and_shadow() {
    let style = TextBox::tight()
        .with_color([255, 255, 255, 0])
        .with_outline([255, 0, 0, 255], 3)
        .with_shadow([0, 255, 0, 255], (24, 24), 0);
    let bytes = render_text("Title", style).await;
    let rendered = image::load_from_memory(&bytes).unwrap().into_rgba8();
    assert!(rendered.pixels().any(|p| p.0 == [255, 0, 0, 255]));
    assert!(rendered.pixels().any(|p| p.0 == [0, 255, 0, 255]));
    assert!(!rendered.pixels().any(|p| p.0 == [255, 255, 255, 255]));
}

fn tool(program: &str, args: &[&str]) -> Vec<u8> {
    let out = Command::new(program).args(args).output().unwrap();
    assert!(
        out.status.success(),
        "{program} {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}
fn clip(path: &Path, filter: &str, audio: Option<&str>, length: &str) {
    let mut args = vec![
        "-v",
        "error",
        "-filter_threads",
        "1",
        "-f",
        "lavfi",
        "-i",
        filter,
    ];
    if let Some(audio) = audio {
        args.extend(["-f", "lavfi", "-i", audio, "-c:a", "aac"]);
    }
    args.extend([
        "-t",
        length,
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
        path.to_str().unwrap(),
    ]);
    tool("ffmpeg", &args);
}
fn frames(path: &Path) -> Vec<u8> {
    tool(
        "ffmpeg",
        &[
            "-v",
            "error",
            "-threads",
            "1",
            "-i",
            path.to_str().unwrap(),
            "-map",
            "0:v:0",
            "-threads",
            "1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "pipe:1",
        ],
    )
}

#[tokio::test]
#[ignore = "requires local FFmpeg and ffprobe"]
async fn real_timed_moving_overlay_preserves_clock_audio_and_atomic_output() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("first.mp4");
    let second = dir.path().join("second.mp4");
    let motion = dir.path().join("motion.mp4");
    let music = dir.path().join("score.wav");
    clip(
        &first,
        "color=red:s=64x64:r=24",
        Some("sine=f=440:r=48000"),
        "1",
    );
    clip(
        &second,
        "nullsrc=s=64x64:r=24,format=gbrp,geq=r='40+4*N':g='80+4*N':b=10",
        Some("sine=f=550:r=48000"),
        "1",
    );
    clip(
        &motion,
        "nullsrc=s=64x64:r=12,format=gbrp,geq=r=8:g='20+18*N':b=220",
        Some("sine=f=900:r=48000"),
        "1",
    );
    tool(
        "ffmpeg",
        &[
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "sine=f=660:r=48000:d=2",
            music.to_str().unwrap(),
        ],
    );
    let m = MediaProcessorOptions::default().create().await.unwrap();
    let clean = dir.path().join("clean.mp4");
    let mixed = dir.path().join("mixed.mp4");
    for (path, with_layer) in [(&clean, false), (&mixed, true)] {
        let mix = AudioMix::new([
            AudioClip::new(&music).with_trim(AudioTime::Samples(0)..AudioTime::Samples(96_000))
        ]);
        let req = RenderVideo::new([first.as_path(), second.as_path()], path)
            .with_timing(ClipTiming::Duration)
            .with_canvas(Canvas::exact(64, 64))
            .with_audio_mix(&mix);
        let req = if with_layer {
            req.with_layer(Layer::video(&motion).with_source_offset(4).during(18..30))
        } else {
            req
        };
        m.execute(req).await.unwrap_or_else(|error| {
            panic!(
                "{with_layer}: {error}: {}",
                String::from_utf8_lossy(
                    error
                        .local_media()
                        .and_then(|d| d.stderr())
                        .map_or(&[], |e| e.bytes())
                )
            )
        });
    }
    let plain = frames(&clean);
    let styled = frames(&mixed);
    assert_eq!(styled.len(), 64 * 64 * 3 * 48);
    let px = |bytes: &[u8], i: usize| -> [u8; 3] {
        let offset = i * 64 * 64 * 3 + (32 * 64 + 32) * 3;
        bytes[offset..offset + 3].try_into().unwrap()
    };
    for i in [17, 30, 31, 47] {
        assert!(
            px(&plain, i)
                .into_iter()
                .zip(px(&styled, i))
                .all(|(a, b)| a.abs_diff(b) <= 5),
            "frame {i}: plain {:?}, composed {:?}",
            px(&plain, i),
            px(&styled, i)
        );
    }
    for i in 18..30 {
        assert!(px(&styled, i)[2] > 190, "frame {i}: {:?}", px(&styled, i));
    }
    assert!(px(&styled, 18)[1] > 40);
    assert!(px(&styled, 29)[1] > px(&styled, 18)[1] + 55);
    let sound = |p: &Path| {
        tool(
            "ffmpeg",
            &[
                "-v",
                "error",
                "-i",
                p.to_str().unwrap(),
                "-map",
                "0:a:0",
                "-f",
                "s16le",
                "pipe:1",
            ],
        )
    };
    assert_eq!(
        sound(&clean),
        sound(&mixed),
        "overlay must preserve both mixed audio inputs"
    );
    let failed = dir.path().join("short.mp4");
    let err = m
        .execute(
            RenderVideo::new([first.as_path(), second.as_path()], &failed)
                .with_timing(ClipTiming::Duration)
                .with_layer(Layer::video(&motion).with_source_offset(23).during(18..30)),
        )
        .await
        .unwrap_err();
    assert_eq!(err.local_media().unwrap().input_index, Some(2));
    assert!(!failed.exists());
    std::fs::write(&failed, b"existing").unwrap();
    let err = m
        .execute(RenderVideo::new([first.as_path()], &failed).with_timing(ClipTiming::Duration))
        .await
        .unwrap_err();
    assert_eq!(err.local_media().unwrap().issue, LocalIssue::TargetExists);
    assert_eq!(std::fs::read(&failed).unwrap(), b"existing");
}

#[tokio::test]
#[ignore = "requires local FFmpeg and ffprobe"]
async fn real_blends_match_still_pixels_and_layer_fades() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("base.png");
    let layer = dir.path().join("layer.png");
    image::RgbaImage::from_pixel(64, 64, image::Rgba([64, 64, 64, 255]))
        .save(&path)
        .unwrap();
    image::RgbaImage::from_pixel(64, 64, image::Rgba([192, 192, 192, 128]))
        .save(&layer)
        .unwrap();
    let m = MediaProcessorOptions::default().create().await.unwrap();
    for mode in [
        Blend::Normal,
        Blend::Multiply,
        Blend::Screen,
        Blend::Overlay,
        Blend::Add,
    ] {
        let path_out = dir.path().join(format!("{mode:?}.mp4"));
        let options = Layer::image(&layer)
            .with_fit(Fit::new(Canvas::exact(64, 64), Framing::Contain))
            .with_blend(mode);
        let mut png = Vec::new();
        ImageProcessor::new()
            .execute(RenderImage::new(&path, &mut png).with_layer(options.clone()))
            .await
            .unwrap();
        let expected = image::load_from_memory(&png).unwrap().into_rgb8()[(32, 32)][0];
        m.execute(
            RenderVideo::new([Clip::image(&path, 8)], &path_out)
                .with_framing(Framing::Cover)
                .with_layer(options.with_fade_in(2).with_fade_out(2).during(1..7)),
        )
        .await
        .unwrap();
        let decoded = frames(&path_out);
        let center = |i| decoded[i * 64 * 64 * 3 + (32 * 64 + 32) * 3];
        for i in [0usize, 1, 6, 7] {
            assert!(
                center(i).abs_diff(64) <= 5,
                "{mode:?} frame {i}: {}",
                center(i)
            );
        }
        for i in [2usize, 3, 5] {
            assert!(
                center(i).abs_diff(expected) <= 5,
                "{mode:?} frame {i}: {} vs {expected}",
                center(i)
            );
        }
    }
}

#[tokio::test]
async fn still_layer_fit_order_and_clipping_are_deterministic() {
    let encode = |im: image::RgbaImage| {
        let mut output = Cursor::new(Vec::new());
        im.write_to(&mut output, image::ImageFormat::Png).unwrap();
        output.into_inner()
    };
    let base = encode(image::RgbaImage::new(20, 20));
    let red = encode(image::RgbaImage::from_pixel(
        8,
        4,
        image::Rgba([255, 0, 0, 255]),
    ));
    let blue = encode(image::RgbaImage::from_pixel(
        10,
        10,
        image::Rgba([0, 0, 255, 255]),
    ));
    let mut output = Vec::new();
    let processor = ImageProcessor::new();
    processor
        .execute(
            RenderImage::new(&base, &mut output)
                .with_layer(
                    Layer::image(&red)
                        .with_fit(Fit::new(Canvas::exact(10, 10), Framing::Contain))
                        .offset(-3, 0),
                )
                .with_layer(
                    Layer::image(&blue)
                        .with_width(Size::percent_of_width(15.))
                        .offset(1, 4),
                ),
        )
        .await
        .unwrap();
    let img = image::load_from_memory(&output).unwrap().to_rgba8();
    assert_eq!(img[(0, 0)][3], 0);
    assert_eq!(img[(0, 4)].0, [255, 0, 0, 255]);
    assert_eq!(img[(1, 4)].0, [0, 0, 255, 255]);
    assert_eq!(img[(7, 4)][3], 0);
    let error = processor
        .execute(
            RenderImage::new(&base, &mut output).with_layer(
                Layer::image(&red)
                    .with_width(Size::pixels(2))
                    .with_fit(Fit::new(Canvas::exact(10, 10), Framing::Cover)),
            ),
        )
        .await
        .unwrap_err();
    assert_eq!(error.local_media().unwrap().input_index, Some(1));
    let error = processor
        .execute(
            RenderImage::new(&base, &mut output).with_layer(Layer::video(Path::new("unused.mp4"))),
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("video output"));
}

#[tokio::test]
#[ignore = "requires local FFmpeg and ffprobe"]
async fn real_assemble_rotates_a_moving_layer_and_rejects_out_of_bounds_window() {
    let dir = tempfile::tempdir().unwrap();
    let primary = dir.path().join("primary.mp4");
    let motion = dir.path().join("motion.mp4");
    let out = dir.path().join("rotated.mp4");
    clip(&primary, "color=red:s=64x64:r=24", None, "1");
    clip(&motion, "color=blue:s=48x24:r=12", None, "1");
    let m = MediaProcessorOptions::default().create().await.unwrap();
    m.execute(
        RenderVideo::new([primary.as_path()], &out)
            .with_audio(VideoAudio::Silent)
            .with_fps(24)
            .with_layer(
                Layer::video(&motion)
                    .rotate_degrees(90.)
                    .at(Anchor::Center)
                    .during(4..20),
            ),
    )
    .await
    .unwrap();
    let output = frames(&out);
    assert_eq!(output.len(), 64 * 64 * 3 * 24);
    let rgb = |f: usize, x: usize, y: usize| -> (u8, u8) {
        let pos: usize = (f * 64 * 64 + y * 64 + x) * 3;
        (output[pos], output[pos + 2])
    };
    assert!(rgb(3, 32, 12).0 > 200);
    assert!(rgb(4, 32, 12).1 > 200);
    assert!(rgb(4, 12, 32).0 > 200);
    assert!(rgb(20, 32, 12).0 > 200);
    let bad = dir.path().join("failed.mp4");
    let error = m
        .execute(
            RenderVideo::new([primary.as_path()], &bad)
                .with_audio(VideoAudio::Silent)
                .with_fps(24)
                .with_layer(Layer::video(&motion).during(20..25)),
        )
        .await
        .unwrap_err();
    assert_eq!(error.local_media().unwrap().input_index, Some(1));
    assert!(!bad.exists());
}

#[tokio::test]
#[ignore = "requires local FFmpeg and ffprobe"]
async fn real_timed_layers_use_strict_half_open_ranges() {
    let dir = tempfile::tempdir().unwrap();
    let primary = dir.path().join("primary.mp4");
    let mark = dir.path().join("mark.png");
    let out = dir.path().join("mixed.mp4");
    clip(&primary, "color=black:s=64x64:r=24", None, "1");
    image::RgbaImage::from_pixel(16, 16, image::Rgba([255; 4]))
        .save(&mark)
        .unwrap();
    let m = MediaProcessorOptions::default().create().await.unwrap();
    m.execute(
        RenderVideo::new([primary.as_path()], &out)
            .with_audio(VideoAudio::Silent)
            .with_layer(Layer::image(&mark).during(18..24))
            .with_layer(
                Layer::image(&mark)
                    .with_blend(Blend::Normal)
                    .at(Anchor::BottomRight),
            ),
    )
    .await
    .unwrap();
    let decoded = frames(&out);
    assert_eq!(decoded.len(), 24 * 64 * 64 * 3);
    let top_left = |i| decoded[i * 64 * 64 * 3 + (8 * 64 + 8) * 3];
    let bottom_right = |i| decoded[i * 64 * 64 * 3 + (56 * 64 + 56) * 3];
    assert!(top_left(17usize) < 10);
    assert!(top_left(18usize) > 245);
    assert!(top_left(23usize) > 245);
    assert!(bottom_right(0usize) > 245);

    // Both timing policies reject out-of-bounds ranges.
    let bad = dir.path().join("failed.mp4");
    let err = m
        .execute(
            RenderVideo::new([primary.as_path()], &bad)
                .with_audio(VideoAudio::Silent)
                .with_layer(Layer::image(&mark).with_blend(Blend::Normal).during(18..99)),
        )
        .await
        .unwrap_err();
    assert_eq!(err.local_media().unwrap().input_index, Some(1));
    let err = m
        .execute(
            RenderVideo::new([primary.as_path()], &bad)
                .with_timing(ClipTiming::Duration)
                .with_layer(Layer::image(&mark).during(18..99)),
        )
        .await
        .unwrap_err();
    assert_eq!(err.local_media().unwrap().input_index, Some(1));
    assert!(!bad.exists());
}

#[cfg(unix)]
async fn recording_processor(dir: &Path) -> mediacogs::MediaProcessor {
    use std::os::unix::fs::PermissionsExt;
    let traced = dir.join("traced-ffmpeg");
    std::fs::write(
        &traced,
        r#"#!/bin/sh
set -eu
{ printf '\nffmpeg\n'; printf '%s\n' "$@"; } >> "${0%/*}/ffmpeg-commands"
exec ffmpeg "$@"
"#,
    )
    .unwrap();
    std::fs::set_permissions(&traced, std::fs::Permissions::from_mode(0o755)).unwrap();
    let ffprobe = String::from_utf8(tool("sh", &["-c", "command -v ffprobe"])).unwrap();
    MediaProcessorOptions::default()
        .with_tools(traced, ffprobe.trim())
        .create()
        .await
        .unwrap()
}

#[cfg(unix)]
#[tokio::test]
#[ignore = "requires local FFmpeg and ffprobe"]
async fn real_composition_decodes_still_once_and_blends_only_the_visible_rectangle() {
    let dir = tempfile::tempdir().unwrap();
    let primary = dir.path().join("primary.mp4");
    let mark = dir.path().join("mark.png");
    let out = dir.path().join("mixed.mp4");
    clip(&primary, "color=black:s=64x64:r=24", None, "1");
    image::RgbaImage::from_pixel(16, 16, image::Rgba([255; 4]))
        .save(&mark)
        .unwrap();
    let m = recording_processor(dir.path()).await;
    m.execute(
        RenderVideo::new([primary.as_path()], &out)
            .with_timing(ClipTiming::Duration)
            .with_layer(Layer::image(&mark).with_opacity(0.))
            .with_layer(
                Layer::image(&mark)
                    .offset(-5, 9)
                    .with_blend(Blend::Screen)
                    .during(12..21),
            )
            .with_layer(Layer::image(&mark).at(Anchor::BottomRight).during(19..22)),
    )
    .await
    .unwrap();
    let commands = std::fs::read_to_string(dir.path().join("ffmpeg-commands")).unwrap();
    assert!(!commands.lines().any(|arg| arg == "-loop"));
    assert!(!commands.lines().any(|arg| arg == "-filter_complex_threads"));
    assert!(!commands.contains("layer-0.png"));
    assert!(commands.contains("tpad=stop=8:stop_mode=clone"));
    assert!(commands.contains("crop=11:16:5:0:exact=1"));
    assert!(commands.contains("crop=11:16:0:9:exact=1"));
    assert!(!commands.contains("all_expr=B"));

    let decoded = frames(&out);
    assert_eq!(decoded.len(), 24 * 64 * 64 * 3);
    let pixel = |i: usize, x: usize, y: usize| decoded[(i * 64 * 64 + y * 64 + x) * 3];
    assert!(pixel(11, 5, 14) < 10);
    assert!(pixel(12, 5, 14) > 245);
    assert!(pixel(20, 5, 14) > 245);
    assert!(pixel(21, 5, 14) < 10);
    assert!(pixel(20, 20, 14) < 10);
    assert!(pixel(21, 56, 56) > 245);
    assert!(pixel(22, 56, 56) < 10);
}

#[tokio::test]
#[ignore = "requires local FFmpeg and ffprobe"]
async fn real_invisible_layers_preserve_picture_and_still_validate_inputs() {
    let dir = tempfile::tempdir().unwrap();
    let primary = dir.path().join("primary.mp4");
    let mark = dir.path().join("mark.png");
    let clean = dir.path().join("clean.mp4");
    let composed = dir.path().join("composed.mp4");
    clip(&primary, "smptehdbars=s=64x64:r=24", None, "1");
    image::RgbaImage::from_pixel(16, 16, image::Rgba([255; 4]))
        .save(&mark)
        .unwrap();
    let m = MediaProcessorOptions::default().create().await.unwrap();
    m.execute(RenderVideo::new([primary.as_path()], &clean).with_timing(ClipTiming::Duration))
        .await
        .unwrap();
    m.execute(
        RenderVideo::new([primary.as_path()], &composed)
            .with_timing(ClipTiming::Duration)
            .with_layer(Layer::image(&mark).with_opacity(0.))
            .with_layer(
                Layer::image(&mark)
                    .offset(100, 100)
                    .with_blend(Blend::Screen),
            ),
    )
    .await
    .unwrap();
    assert_eq!(frames(&clean), frames(&composed));

    let assemble_clean = dir.path().join("assemble-clean.mp4");
    let assemble_out = dir.path().join("assemble-out.mp4");
    m.execute(
        RenderVideo::new([primary.as_path()], &assemble_clean).with_audio(VideoAudio::Silent),
    )
    .await
    .unwrap();
    m.execute(
        RenderVideo::new([primary.as_path()], &assemble_out)
            .with_audio(VideoAudio::Silent)
            .with_layer(Layer::image(&mark).with_opacity(0.))
            .with_layer(Layer::image(&mark).offset(100, 100)),
    )
    .await
    .unwrap();
    assert_eq!(frames(&assemble_clean), frames(&assemble_out));

    let missing = dir.path().join("missing.png");
    let bad = dir.path().join("failed.mp4");
    let err = m
        .execute(
            RenderVideo::new([primary.as_path()], &bad)
                .with_timing(ClipTiming::Duration)
                .with_layer(Layer::image(&missing).with_opacity(0.)),
        )
        .await
        .unwrap_err();
    assert_eq!(err.local_media().unwrap().input_index, Some(1));
    assert!(!bad.exists());
}

#[cfg(unix)]
#[tokio::test]
#[ignore = "requires local FFmpeg and ffprobe"]
async fn real_capped_assembly_bounds_preflight_and_omits_unused_clips() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("first.mp4");
    let second = dir.path().join("second.mp4");
    let unused = dir.path().join("unused.mp4");
    let soundtrack = dir.path().join("soundtrack.wav");
    let mark = dir.path().join("mark.png");
    let out = dir.path().join("capped.mp4");
    clip(&first, "color=red:s=64x64:r=12", None, "0.5");
    clip(&second, "color=blue:s=64x64:r=24", None, "3");
    // Leave the omitted video missing. Even an ffprobe invocation would fail.
    assert!(!unused.exists());
    tool(
        "ffmpeg",
        &[
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "sine=f=431:r=48000:d=1",
            soundtrack.to_str().unwrap(),
        ],
    );
    image::RgbaImage::from_pixel(16, 16, image::Rgba([255; 4]))
        .save(&mark)
        .unwrap();
    let m = recording_processor(dir.path()).await;
    m.execute(
        RenderVideo::new([first.as_path(), second.as_path(), unused.as_path()], &out)
            .with_max_seconds(1)
            .with_audio(VideoAudio::Replace(&soundtrack))
            .with_layer(Layer::image(&mark).with_blend(Blend::Screen)),
    )
    .await
    .unwrap();
    let trace = std::fs::read_to_string(dir.path().join("ffmpeg-commands")).unwrap();
    assert!(!trace.contains("unused.mp4"));
    assert!(trace.contains("[2:a:0]"));
    let preflights: Vec<&str> = trace
        .split("\nffmpeg\n")
        .filter(|s| s.contains("-progress\n"))
        .collect();
    assert_eq!(preflights.len(), 2);
    assert!(preflights[0].contains("-frames:v\n24\n"));
    assert!(preflights[1].contains("-frames:v\n12\n"));
    let decoded = frames(&out);
    assert_eq!(decoded.len(), 24 * 64 * 64 * 3);
    let center = |i| (i * 64 * 64 + 32 * 64 + 32) * 3;
    assert!(decoded[center(11usize)] > 200);
    assert!(decoded[center(12usize) + 2] > 200);

    let bad = dir.path().join("failed.mp4");
    let missing = dir.path().join("missing.png");
    let err = m
        .execute(
            RenderVideo::new([first.as_path(), second.as_path(), unused.as_path()], &bad)
                .with_max_seconds(1)
                .with_audio(VideoAudio::Replace(&soundtrack))
                .with_layer(Layer::image(&missing).with_blend(Blend::Screen)),
        )
        .await
        .unwrap_err();
    assert_eq!(err.local_media().unwrap().input_index, Some(4));
    assert!(!bad.exists());
}

#[tokio::test]
async fn measured_text_boxes_and_procedural_layers_share_bounds_and_preserve_alpha() {
    let image = ImageProcessor::new();
    let title = "नई दिल्ली • New Delhi";
    let layout = TextBox::tight()
        .with_font_size(28)
        .with_padding(10, 8)
        .with_outline([0, 0, 0, 255], 2)
        .with_shadow([0, 0, 0, 180], (2, 4), 2);
    let measured = image
        .execute(MeasureText::new(layout, title))
        .await
        .unwrap();
    let rendered = render_text(title, layout).await;
    let png = image::load_from_memory(&rendered).unwrap();
    assert_eq!(measured, Canvas::exact(png.width(), png.height()));
    let mut panel = Vec::new();
    image
        .execute(
            RenderImage::blank(measured, &mut panel)
                .with_layer(Layer::color([10, 30, 50, 170]).with_radius(8))
                .with_layer(Layer::text(layout, title)),
        )
        .await
        .unwrap();
    let pixels = image::load_from_memory(&panel).unwrap().into_rgba8();
    assert_eq!(pixels[(0, 0)][3], 0);
    assert_eq!(pixels[(pixels.width() / 2, 0)].0, [10, 30, 50, 170]);
    assert!(pixels.pixels().any(|p| p[3] == 255));
    image
        .execute(
            RenderImage::blank(Canvas::exact(3, 3), &mut panel).with_layer(Layer::gradient(
                Gradient::linear([255, 0, 0, 0], [0, 0, 255, 255], 0.),
            )),
        )
        .await
        .unwrap();
    let pixels = image::load_from_memory(&panel).unwrap().into_rgba8();
    assert_eq!(pixels[(1, 1)].0, [0, 0, 255, 128]);
    assert_eq!(pixels[(2, 1)].0, [0, 0, 255, 255]);
    image
        .execute(
            RenderImage::blank(Canvas::exact(3, 3), &mut panel).with_layer(Layer::gradient(
                Gradient::radial([1, 2, 3, 255], [4, 5, 6, 255]),
            )),
        )
        .await
        .unwrap();
    let pixels = image::load_from_memory(&panel).unwrap().into_rgba8();
    assert_eq!(pixels[(1, 1)].0, [1, 2, 3, 255]);
    assert_eq!(pixels[(1, 0)].0, [4, 5, 6, 255]);
    let original = panel.clone();
    for layer in [
        Layer::color([0; 4]).during(0..2),
        Layer::gradient(Gradient::linear([0; 4], [1; 4], f32::NAN)),
        Layer::color([0; 4]).with_radius(2),
    ] {
        let error = image
            .execute(RenderImage::blank(Canvas::exact(3, 3), &mut panel).with_layer(layer))
            .await
            .unwrap_err();
        assert_eq!(error.local_media().unwrap().input_index, Some(1));
        assert_eq!(panel, original);
    }
}
#[tokio::test]
async fn fixed_text_distinguishes_alignment_placement_and_overflow() {
    let image = ImageProcessor::new();
    let layout = TextBox::fixed(180, 44)
        .with_font_size(68)
        .with_alignment(Anchor::BottomRight);
    assert!(
        image
            .execute(MeasureText::new(layout, "Delhi"))
            .await
            .is_err()
    );
    for overflow in [TextOverflow::Shrink { min_size: 12 }, TextOverflow::Clip] {
        let style = layout.with_overflow(overflow);
        assert_eq!(
            image
                .execute(MeasureText::new(style, "Delhi"))
                .await
                .unwrap(),
            Canvas::exact(180, 44)
        );
        let pixels = image::load_from_memory(&render_text("Delhi", style).await)
            .unwrap()
            .into_rgba8();
        assert!(pixels.pixels().any(|p| p[3] > 0));
        assert_eq!(pixels.dimensions(), (180, 44));
    }
    let mut out = Vec::new();
    let relative = TextBox::fixed(Size::percent_of_width(50.), Size::percent_of_height(50.))
        .with_alignment(Anchor::BottomRight)
        .with_font_size(Size::percent_of_height(50.));
    image
        .execute(
            RenderImage::blank(Canvas::exact(200, 100), &mut out)
                .with_layer(Layer::text(relative, "A").at(Anchor::BottomLeft)),
        )
        .await
        .unwrap();
    let pixels = image::load_from_memory(&out).unwrap().into_rgba8();
    let ink: Vec<_> = pixels
        .enumerate_pixels()
        .filter(|(_, _, p)| p[3] > 0)
        .collect();
    assert_eq!(ink.iter().map(|(x, _, _)| *x).max(), Some(99));
    assert_eq!(ink.iter().map(|(_, y, _)| *y).max(), Some(99));
}

#[tokio::test]
#[ignore = "requires local FFmpeg and ffprobe"]
async fn real_mixed_clips_dissolve_at_both_boundaries_and_preserve_embedded_audio() {
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name);
    let first = path("red.png");
    let last = path("blue.png");
    for (p, color) in [(&first, [255u8, 0, 0]), (&last, [0, 0, 255])] {
        image::RgbImage::from_pixel(64, 64, image::Rgb(color))
            .save(p)
            .unwrap();
    }
    let bytes = std::fs::read(&last).unwrap();
    let green = path("green.mp4");
    clip(
        &green,
        "color=lime:s=64x64:r=12",
        Some("sine=f=440:r=48000"),
        "1",
    );
    let m = MediaProcessorOptions::default().create().await.unwrap();
    let out = path("mixed.mp4");
    m.execute(
        RenderVideo::new(
            [
                Clip::image(&first, 18),
                Clip::video(&green),
                Clip::image(&bytes, 12),
            ],
            &out,
        )
        .with_transition_after(0, Transition::dissolve(6))
        .with_transition_after(1, Transition::dissolve(6))
        .with_layer(
            Layer::color([255; 4])
                .with_fit(Fit::cover(8, 8))
                .during(10..22),
        ),
    )
    .await
    .unwrap();
    let decoded = frames(&out);
    assert_eq!(decoded.len(), 42 * 64 * 64 * 3);
    let pixel = |n: usize, pos: usize| {
        let i = (n * 4096 + pos * 65) * 3;
        &decoded[i..i + 3]
    };
    assert!(pixel(11, 32)[0] > 245 && pixel(12, 32)[1] > 20);
    assert!(pixel(17, 32)[0] > 20 && pixel(18, 32)[1] > 245);
    assert!(pixel(29, 32)[1] > 245 && pixel(30, 32)[2] > 20);
    assert!(pixel(35, 32)[1] > 20 && pixel(36, 32)[2] > 245);
    assert!(pixel(10, 3)[2] > 235 && pixel(21, 3)[2] > 235 && pixel(22, 3)[2] < 20);
    let sound = tool(
        "ffmpeg",
        &[
            "-v",
            "error",
            "-i",
            out.to_str().unwrap(),
            "-ac",
            "1",
            "-ar",
            "48000",
            "-f",
            "s16le",
            "pipe:1",
        ],
    );
    let level = |n: usize| {
        sound[n * 4000..(n + 1) * 4000]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs())
            .max()
            .unwrap()
    };
    assert!(level(10) < 50 && level(20) > 1500 && level(38) < 50);
    assert!(level(13) < level(16) && level(31) > level(34));
    let slides = path("slides.mp4");
    m.execute(
        RenderVideo::new(
            [
                Clip::image(&first, 1),
                Clip::image(&bytes, 3),
                Clip::image(&first, 5),
            ],
            &slides,
        )
        .with_fps(30),
    )
    .await
    .unwrap();
    let decoded = frames(&slides);
    assert_eq!(decoded.len(), 9 * 64 * 64 * 3);
    for (n, frame) in decoded.as_chunks::<{ 64 * 64 * 3 }>().0.iter().enumerate() {
        assert!(frame[if (1..4).contains(&n) { 2 } else { 0 }] > 245);
    }
    let failed = path("invalid.mp4");
    for invalid in [
        Clip::image(&bytes, 0),
        Clip::video(&green).with_pan_zoom(Rect::new(0, 0, 0, 64), Rect::new(0, 0, 64, 64)),
    ] {
        let request = RenderVideo::new([Clip::image(&first, 30), invalid], &failed);
        for request in [request.clone().with_max_seconds(1), request] {
            let error = m.execute(request).await.unwrap_err();
            assert_eq!(error.local_media().unwrap().input_index, Some(1));
            assert!(!failed.exists());
        }
    }
}
#[tokio::test]
#[ignore = "requires local FFmpeg and ffprobe"]
async fn real_video_radius_full_canvas_and_silent_policy() {
    let dir = tempfile::tempdir().unwrap();
    let primary = dir.path().join("black.mp4");
    let moving = dir.path().join("white.mp4");
    let result = dir.path().join("result.mp4");
    clip(
        &primary,
        "color=black:s=64x64:r=24",
        Some("sine=f=320:r=48000"),
        "1",
    );
    clip(
        &moving,
        "color=white:s=32x32:r=24",
        Some("sine=f=800:r=48000"),
        "1",
    );
    let m = MediaProcessorOptions::default().create().await.unwrap();
    m.execute(
        RenderVideo::new([&primary], &result)
            .with_audio(VideoAudio::Silent)
            .with_layer(
                Layer::video(&moving)
                    .with_framing(Framing::Cover)
                    .with_radius(20),
            ),
    )
    .await
    .unwrap();
    let rgb = frames(&result);
    assert!(rgb[0] < 10 && rgb[(64 * 32 + 32) * 3] > 245);
    assert!(
        m.execute(mediacogs::ProbeMedia::new(&result))
            .await
            .unwrap()
            .audio()
            .is_none()
    );
}

#[tokio::test]
#[ignore = "requires local FFmpeg and ffprobe"]
async fn real_fractional_samples_per_frame_and_independent_soundtrack() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("clip.mp4");
    let result = dir.path().join("placed.mp4");
    let invalid = dir.path().join("too-long.mp4");
    let music = dir.path().join("score.wav");
    clip(
        &source,
        "color=red:s=64x64:r=24",
        Some("sine=f=880:r=48000"),
        "0.5",
    );
    tool(
        "ffmpeg",
        &[
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "sine=f=220:r=48000:d=2",
            music.to_str().unwrap(),
        ],
    );
    let m = MediaProcessorOptions::default().create().await.unwrap();
    // Each half-second clip rounds to 15 frames at 29 fps. The 28-frame
    // result ends at round(28 * 48000 / 29), independent of the two cuts.
    let total = (28 * 48_000 + 14) / 29;
    let score = |end| {
        AudioMix::new([
            AudioClip::new(&music).with_trim(AudioTime::Samples(0)..AudioTime::Samples(end))
        ])
    };
    let bad = score(total + 1);
    let good = score(total);
    let request = |output, mix| {
        RenderVideo::new([&source, &source], output)
            .with_fps(29)
            .with_timing(ClipTiming::Duration)
            .with_transition_after(0, Transition::dissolve(2))
            .with_audio(VideoAudio::Replace(&music))
            .with_audio_mix(mix)
    };
    let err = m.execute(request(&invalid, &bad)).await.unwrap_err();
    assert_eq!(err.local_media().unwrap().input_index, Some(3));
    assert!(!invalid.exists());
    m.execute(request(&result, &good)).await.unwrap();
    assert_eq!(frames(&result).len(), 28 * 64 * 64 * 3);
    let raw = tool(
        "ffmpeg",
        &[
            "-v",
            "error",
            "-i",
            result.to_str().unwrap(),
            "-ac",
            "1",
            "-ar",
            "48000",
            "-f",
            "s16le",
            "pipe:1",
        ],
    );
    let pcm = raw.as_chunks::<2>().0;
    assert!((total..total + 1024).contains(&(pcm.len() as u64)));
    let strength = |hz: f64| {
        let mut sin = 0.;
        let mut cos = 0.;
        for (n, b) in pcm.iter().take(24000).enumerate() {
            let sample = f64::from(i16::from_le_bytes(*b));
            let (s, c) = (std::f64::consts::TAU * hz * n as f64 / 48000.).sin_cos();
            sin += s * sample;
            cos += c * sample;
        }
        sin.hypot(cos) / 24000.
    };
    assert!(strength(220.) > 500.);
    assert!(strength(880.) < 20.);
}

#[tokio::test]
#[ignore = "requires local FFmpeg and ffprobe"]
async fn real_single_frame_clips_survive_straight_cuts_without_preflight() {
    let dir = tempfile::tempdir().unwrap();
    let png = dir.path().join("one.png");
    let single = dir.path().join("single.mp4");
    let assembled = dir.path().join("assembled.mp4");
    image::RgbImage::from_pixel(64, 64, image::Rgb([255u8, 0, 0]))
        .save(&png)
        .unwrap();
    let m = MediaProcessorOptions::default().create().await.unwrap();
    m.execute(RenderVideo::new([Clip::image(&png, 1)], &single))
        .await
        .unwrap();
    m.execute(
        RenderVideo::new([&single, &single, &single], &assembled)
            .with_layer(Layer::color([255; 4]).with_fit(Fit::cover(8, 8))),
    )
    .await
    .unwrap();
    let metadata = m
        .execute(mediacogs::MeasurePictureTiming::new(&assembled))
        .await
        .unwrap();
    assert_eq!(frames(&assembled).len(), 3 * 64 * 64 * 3);
    assert!(
        metadata
            .duration
            .abs_diff(std::time::Duration::from_millis(125))
            <= std::time::Duration::from_micros(2)
    );
}

/// Make a non-variable, bold italic face from the bundled font's directory
/// in memory so this fixture never depends on the host font collection.
fn bold_italic_fixture() -> Vec<u8> {
    let mut bytes = std::fs::read(title_font()).unwrap();
    let count = usize::from(u16::from_be_bytes([bytes[4], bytes[5]]));
    let mut os2 = None;
    for record in bytes[12..12 + count * 16].as_chunks_mut::<16>().0 {
        if &record[..4] == b"OS/2" {
            os2 = Some(u32::from_be_bytes(record[8..12].try_into().unwrap()) as usize);
        }
        if &record[..4] == b"fvar" {
            record[..4].copy_from_slice(b"test");
        }
    }
    let offset = os2.unwrap();
    bytes[offset + 4..offset + 6].copy_from_slice(&700u16.to_be_bytes());
    bytes[offset + 62..offset + 64].copy_from_slice(&0x21u16.to_be_bytes());
    bytes
}

#[tokio::test]
async fn custom_face_supplies_only_unspecified_weight_and_style() {
    let font = bold_italic_fixture();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("custom.ttf");
    std::fs::write(&file, &font).unwrap();
    let layout = TextBox::tight().with_font(Font::bytes(&font));
    let expected = render_text(
        "Delhi",
        layout.with_weight(700).with_font_style(FontStyle::Italic),
    )
    .await;
    for style in [
        layout,
        layout.with_font(Font::file(&file)),
        layout.with_weight(700),
        layout.with_font_style(FontStyle::Italic),
    ] {
        assert_eq!(render_text("Delhi", style).await, expected);
    }
    for style in [
        layout.with_weight(400),
        layout.with_font_style(FontStyle::Normal),
        layout.with_weight(0),
    ] {
        let mut out = vec![42];
        let error = ImageProcessor::new()
            .execute(RenderText::new(style, "Delhi", &mut out))
            .await
            .unwrap_err();
        assert_eq!(
            error.local_media().unwrap().issue,
            LocalIssue::InvalidRequest
        );
        assert_eq!(out, [42]);
    }
}

#[tokio::test]
async fn measured_wide_text_is_reusable_on_a_blank_or_fitted_still() {
    let images = ImageProcessor::new();
    for (width, height) in [(4200, 80), (80, 8192), (8192, 80)] {
        let layout = TextBox::fixed(width, height).with_font_size(20);
        let canvas = images
            .execute(MeasureText::new(layout, "Delhi"))
            .await
            .unwrap();
        assert_eq!(canvas, Canvas::exact(width, height));
        let title = render_text("Delhi", layout).await;
        let mut output = Vec::new();
        images
            .execute(
                RenderImage::blank(canvas, &mut output)
                    .with_layer(Layer::color([10, 20, 30, 255]).with_fit(Fit::cover(width, height)))
                    .with_layer(Layer::text(layout, "Delhi")),
            )
            .await
            .unwrap();
        let pixels = image::load_from_memory(&output).unwrap().to_rgba8();
        assert_eq!(pixels.dimensions(), (width, height));
        assert_eq!(pixels[(width - 1, height - 1)].0, [10, 20, 30, 255]);
        assert!(pixels.pixels().any(|p| p[0] > 200));
        images
            .execute(RenderImage::new(&title, &mut output).with_fit(Fit::contain(width, height)))
            .await
            .unwrap();
        assert_eq!(output, title);
        let relative = TextBox::fixed(
            Size::percent_of_width(100.0),
            Size::percent_of_height(100.0),
        )
        .with_font_size(20);
        images
            .execute(
                RenderImage::blank(canvas, &mut output)
                    .with_layer(Layer::image(&title).with_width(Size::percent_of_width(100.0)))
                    .with_layer(Layer::text(relative, "Delhi")),
            )
            .await
            .unwrap();
    }
    // The outer dimensions fit, but the effects buffer exceeds the allocation budget.
    let padded = TextBox::tight().with_padding(3900, 3900);
    let mut out = vec![7];
    assert!(images.execute(MeasureText::new(padded, "A")).await.is_err());
    assert!(
        images
            .execute(RenderText::new(padded, "A", &mut out))
            .await
            .is_err()
    );
    assert_eq!(out, [7]);
    for width in [0, 8193] {
        let mut out = vec![7];
        assert!(
            images
                .execute(MeasureText::new(TextBox::fixed(width, 80), "Delhi"))
                .await
                .is_err()
        );
        assert!(
            images
                .execute(RenderImage::blank(Canvas::exact(width, 80), &mut out))
                .await
                .is_err()
        );
        assert_eq!(out, [7]);
    }
}

#[tokio::test]
#[ignore = "requires local FFmpeg and ffprobe"]
async fn real_unmixed_replacement_keeps_its_sample_rate_and_layout() {
    use mediacogs::ProbeMedia;
    let dir = tempfile::tempdir().unwrap();
    let primary = dir.path().join("picture.mp4");
    clip(
        &primary,
        "color=red:s=64x64:r=24",
        Some("sine=f=880:r=48000"),
        "1",
    );
    let media = MediaProcessorOptions::default().create().await.unwrap();
    for (name, layout, channels, duration) in
        [("surround", "5.1", 6, "0.5"), ("mono", "mono", 1, "2")]
    {
        let audio = dir.path().join(format!("{name}.wav"));
        let output = dir.path().join(format!("{name}.mp4"));
        let source = format!("anullsrc=r=44100:cl={layout}:d={duration}");
        tool(
            "ffmpeg",
            &[
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                &source,
                audio.to_str().unwrap(),
            ],
        );
        media
            .execute(RenderVideo::new([&primary], &output).with_audio(VideoAudio::Replace(&audio)))
            .await
            .unwrap();
        let info = media.execute(ProbeMedia::new(&output)).await.unwrap();
        let track = info.audio().unwrap();
        assert_eq!(
            (track.channels, track.sample_rate_hz),
            (Some(channels), Some(44100))
        );
        assert!(
            track
                .duration
                .unwrap()
                .abs_diff(std::time::Duration::from_secs(1))
                < std::time::Duration::from_millis(24)
        );
        assert_eq!(frames(&output).len(), 24 * 64 * 64 * 3);
        if channels == 6 {
            let mix = dir.path().join("mixed.mp4");
            media
                .execute(
                    RenderVideo::new([&primary], &mix)
                        .with_audio(VideoAudio::Replace(&audio))
                        .with_audio_mix(&AudioMix::new([AudioClip::new(&audio)
                            .with_trim(AudioTime::Samples(0)..AudioTime::Samples(12000))])),
                )
                .await
                .unwrap();
            let info = media.execute(ProbeMedia::new(&mix)).await.unwrap();
            let track = info.audio().unwrap();
            assert_eq!(
                (track.channels, track.sample_rate_hz),
                (Some(2), Some(48000))
            );
        }
    }
}

#[tokio::test]
#[ignore = "requires local FFmpeg and ffprobe"]
async fn real_cap_excludes_missing_inputs_with_either_clock_and_a_final_fade() {
    use mediacogs::Effect;
    let dir = tempfile::tempdir().unwrap();
    let primary = dir.path().join("primary.mp4");
    clip(
        &primary,
        "color=red:s=64x64:r=24",
        Some("sine=f=440:r=48000"),
        "2",
    );
    let missing = dir.path().join("omitted.mp4");
    let media = MediaProcessorOptions::default().create().await.unwrap();
    for timing in [ClipTiming::Duration, ClipTiming::Decoded] {
        let output = dir.path().join(format!("{timing:?}.mp4"));
        let clips = [
            Clip::video(&primary),
            Clip::video(&missing),
            Clip::image(&missing, 8),
        ];
        media
            .execute(
                RenderVideo::new(clips.clone(), &output)
                    .with_timing(timing)
                    .with_max_seconds(1)
                    .with_effect(Effect::FadeOut { frames: 3 }),
            )
            .await
            .unwrap();
        let rgb = frames(&output);
        assert_eq!(rgb.len(), 24 * 64 * 64 * 3);
        assert!(rgb[0] > 220 && rgb[23 * 64 * 64 * 3] < 10);
        let failed = dir.path().join("failed.mp4");
        let error = media
            .execute(
                RenderVideo::new(clips, &failed)
                    .with_timing(timing)
                    .with_max_seconds(3),
            )
            .await
            .unwrap_err();
        assert_eq!(error.local_media().unwrap().input_index, Some(1));
        assert!(!failed.exists());
    }
}
