#![cfg(feature = "ffmpeg")]

use mediacogs::{
    AudioMix, Canvas, Fit, ImageProcessor, Layer, Rect, Text,
    audio::{AudioClip, AudioTime},
    error::Issue,
    geometry::{Anchor, Framing, Size},
    layer::{Blend, Gradient},
    text::{Font, FontStyle, TextBox, TextOverflow},
    video::{ClipAudio, ClipTiming, Transition},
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
        .execute(mediacogs::Text::new(value, style).png().to_buffer(&mut png))
        .await
        .unwrap();
    png
}

#[tokio::test]
async fn text_custom_font_file_and_bytes_match_and_can_be_reused() {
    let font = std::fs::read(title_font()).unwrap();
    let style = TextBox::tight()
        .font_size(Size::pixels(42))
        .weight(700)
        .padding(16, 10)
        .outline([5, 10, 40, 255], 2)
        .shadow([0, 0, 0, 155], (2, 5), 3);
    let disk = tempfile::tempdir().unwrap();
    let png = disk.path().join("title.png");
    ImageProcessor::new()
        .execute(
            mediacogs::Text::new(
                "A Journey Through Delhi",
                style.font(Font::file(title_font())),
            )
            .png()
            .to_file(&png),
        )
        .await
        .unwrap();
    let bytes = render_text("A Journey Through Delhi", style.font(Font::bytes(&font))).await;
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
            mediacogs::Image::open(backdrop.get_ref())
                .layer(
                    Layer::image(&png)
                        .anchor(Anchor::Center)
                        .blend(Blend::Screen),
                )
                .png()
                .to_buffer(&mut out),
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
        .font_size(Size::pixels(42))
        .align(Anchor::Center);
    let text = "नई दिल्ली • New Delhi\nनमस्ते दुनिया";
    let bare = render_text(text, style).await;
    let wrap = render_text(
        text,
        TextBox::wrapped(165)
            .font_size(42)
            .align(Anchor::Center)
            .line_spacing(1.8),
    )
    .await;
    let a = image::load_from_memory(&bare).unwrap();
    let b = image::load_from_memory(&wrap).unwrap();
    assert!(a.width() > b.width() && a.height() < b.height());
    let mut output = vec![1, 2, 3];
    let err = ImageProcessor::new()
        .execute(
            mediacogs::Text::new(text, style.font(Font::bytes(b"invalid")))
                .png()
                .to_buffer(&mut output),
        )
        .await
        .unwrap_err();
    assert_eq!(err.diagnostic().unwrap().input_index, Some(0));
    assert_eq!(output, [1, 2, 3]);
    let err = ImageProcessor::new()
        .execute(
            mediacogs::Text::new("Title \u{10330}", style.font(Font::file(title_font())))
                .png()
                .to_buffer(&mut output),
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("missing a glyph"));
    let err = ImageProcessor::new()
        .execute(
            mediacogs::Text::new(
                "title",
                style
                    .font_style(FontStyle::Italic)
                    .font(Font::file(title_font())),
            )
            .png()
            .to_buffer(&mut output),
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("requested weight and style"));
    let err = ImageProcessor::new()
        .execute(
            mediacogs::Text::new("title", TextBox::fixed(2, 2))
                .png()
                .to_buffer(&mut output),
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("exceeds"));
    assert_eq!(output, [1, 2, 3]);
}

#[tokio::test]
async fn transparent_text_fill_preserves_outline_and_shadow() {
    let style = TextBox::tight()
        .color([255, 255, 255, 0])
        .outline([255, 0, 0, 255], 3)
        .shadow([0, 255, 0, 255], (24, 24), 0);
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
    let m = mediacogs::MediaProcessor::system().await.unwrap();
    let clean = dir.path().join("clean.mp4");
    let mixed = dir.path().join("mixed.mp4");
    for (path, with_layer) in [(&clean, false), (&mixed, true)] {
        let mix = AudioMix::from_iter([
            AudioClip::new(&music).trim(AudioTime::Samples(0)..AudioTime::Samples(96_000))
        ]);
        let req = mediacogs::Video::from_iter([first.as_path(), second.as_path()])
            .timing(ClipTiming::Duration)
            .canvas(Canvas::new(64, 64))
            .soundtrack(&mix);
        let req = if with_layer {
            req.layer(Layer::video(&motion, 4).during(18..30))
        } else {
            req
        };
        m.execute(req.mp4(path)).await.unwrap_or_else(|error| {
            panic!(
                "{with_layer}: {error}: {}",
                String::from_utf8_lossy(
                    error
                        .diagnostic()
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
            mediacogs::Video::from_iter([first.as_path(), second.as_path()])
                .timing(ClipTiming::Duration)
                .layer(Layer::video(&motion, 23).during(18..30))
                .mp4(&failed),
        )
        .await
        .unwrap_err();
    assert_eq!(err.diagnostic().unwrap().input_index, Some(2));
    assert!(!failed.exists());
    std::fs::write(&failed, b"existing").unwrap();
    let err = m
        .execute(
            mediacogs::Video::from_iter([first.as_path()])
                .timing(ClipTiming::Duration)
                .mp4(&failed),
        )
        .await
        .unwrap_err();
    assert_eq!(err.diagnostic().unwrap().issue, Issue::TargetExists);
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
    let m = mediacogs::MediaProcessor::system().await.unwrap();
    for mode in [
        Blend::Normal,
        Blend::Multiply,
        Blend::Screen,
        Blend::Overlay,
        Blend::Add,
    ] {
        let path_out = dir.path().join(format!("{mode:?}.mp4"));
        let options = Layer::image(&layer)
            .sizing(mediacogs::layer::Sizing::Fit(Fit::new(
                Canvas::new(64, 64),
                Framing::Contain,
            )))
            .blend(mode);
        let mut png = Vec::new();
        ImageProcessor::new()
            .execute(
                mediacogs::Image::open(&path)
                    .layer(options.clone())
                    .png()
                    .to_buffer(&mut png),
            )
            .await
            .unwrap();
        let expected = image::load_from_memory(&png).unwrap().into_rgb8()[(32, 32)][0];
        m.execute(
            mediacogs::Video::from_iter([mediacogs::video::Clip::Still(
                mediacogs::video::Still::new(&path, 8),
            )])
            .framing(Framing::Cover)
            .layer(options.fade_in(2).fade_out(2).during(1..7))
            .mp4(&path_out),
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
            mediacogs::Image::open(&base)
                .layer(
                    Layer::image(&red)
                        .sizing(mediacogs::layer::Sizing::Fit(Fit::new(
                            Canvas::new(10, 10),
                            Framing::Contain,
                        )))
                        .offset(-3, 0),
                )
                .layer(
                    Layer::image(&blue)
                        .sizing(mediacogs::layer::Sizing::Width(Size::width_percent(15.)))
                        .offset(1, 4),
                )
                .png()
                .to_buffer(&mut output),
        )
        .await
        .unwrap();
    let img = image::load_from_memory(&output).unwrap().to_rgba8();
    assert_eq!(img[(0, 0)][3], 0);
    assert_eq!(img[(0, 4)].0, [255, 0, 0, 255]);
    assert_eq!(img[(1, 4)].0, [0, 0, 255, 255]);
    assert_eq!(img[(7, 4)][3], 0);
    processor
        .execute(
            mediacogs::Image::open(&base)
                .layer(
                    Layer::image(&red)
                        .sizing(mediacogs::layer::Sizing::Width(Size::pixels(2)))
                        .sizing(mediacogs::layer::Sizing::Fit(Fit::cover(10, 10))),
                )
                .png()
                .to_buffer(&mut output),
        )
        .await
        .unwrap();
    let error = processor
        .execute(
            mediacogs::Image::open(&base)
                .layer(Layer::video(Path::new("unused.mp4"), 0))
                .png()
                .to_buffer(&mut output),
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
    let m = mediacogs::MediaProcessor::system().await.unwrap();
    m.execute(
        mediacogs::Video::from_iter([primary.as_path()])
            .clip_audio(ClipAudio::Muted)
            .fps(24)
            .layer(
                Layer::video(&motion, 0)
                    .rotate_degrees(90.)
                    .anchor(Anchor::Center)
                    .during(4..20),
            )
            .mp4(&out),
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
            mediacogs::Video::from_iter([primary.as_path()])
                .clip_audio(ClipAudio::Muted)
                .fps(24)
                .layer(Layer::video(&motion, 0).during(20..25))
                .mp4(&bad),
        )
        .await
        .unwrap_err();
    assert_eq!(error.diagnostic().unwrap().input_index, Some(1));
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
    let m = mediacogs::MediaProcessor::system().await.unwrap();
    m.execute(
        mediacogs::Video::from_iter([primary.as_path()])
            .clip_audio(ClipAudio::Muted)
            .layer(Layer::image(&mark).during(18..24))
            .layer(
                Layer::image(&mark)
                    .blend(Blend::Normal)
                    .anchor(Anchor::BottomRight),
            )
            .mp4(&out),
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
            mediacogs::Video::from_iter([primary.as_path()])
                .clip_audio(ClipAudio::Muted)
                .layer(Layer::image(&mark).blend(Blend::Normal).during(18..99))
                .mp4(&bad),
        )
        .await
        .unwrap_err();
    assert_eq!(err.diagnostic().unwrap().input_index, Some(1));
    let err = m
        .execute(
            mediacogs::Video::from_iter([primary.as_path()])
                .timing(ClipTiming::Duration)
                .layer(Layer::image(&mark).during(18..99))
                .mp4(&bad),
        )
        .await
        .unwrap_err();
    assert_eq!(err.diagnostic().unwrap().input_index, Some(1));
    assert!(!bad.exists());
}

#[cfg(unix)]
async fn recording_processor(dir: &Path) -> mediacogs::MediaProcessor {
    use std::os::unix::fs::PermissionsExt;
    let wrap = |name: &str| {
        let traced = dir.join(format!("traced-{name}"));
        std::fs::write(
            &traced,
            format!(
                r#"#!/bin/sh
set -eu
{{ printf '\n{name}\n'; printf '%s\n' "$@"; }} >> "${{0%/*}}/{name}-commands"
exec {name} "$@"
"#
            ),
        )
        .unwrap();
        std::fs::set_permissions(&traced, std::fs::Permissions::from_mode(0o755)).unwrap();
        traced
    };
    mediacogs::MediaProcessor::with_tools(wrap("ffmpeg"), wrap("ffprobe"))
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
        mediacogs::Video::from_iter([primary.as_path()])
            .timing(ClipTiming::Duration)
            .layer(Layer::image(&mark).opacity(0.))
            .layer(
                Layer::image(&mark)
                    .offset(-5, 9)
                    .blend(Blend::Screen)
                    .during(12..21),
            )
            .layer(
                Layer::image(&mark)
                    .anchor(Anchor::BottomRight)
                    .during(19..22),
            )
            .mp4(&out),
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
    let m = mediacogs::MediaProcessor::system().await.unwrap();
    m.execute(
        mediacogs::Video::from_iter([primary.as_path()])
            .timing(ClipTiming::Duration)
            .mp4(&clean),
    )
    .await
    .unwrap();
    m.execute(
        mediacogs::Video::from_iter([primary.as_path()])
            .timing(ClipTiming::Duration)
            .layer(Layer::image(&mark).opacity(0.))
            .layer(Layer::image(&mark).offset(100, 100).blend(Blend::Screen))
            .mp4(&composed),
    )
    .await
    .unwrap();
    assert_eq!(frames(&clean), frames(&composed));

    let assemble_clean = dir.path().join("assemble-clean.mp4");
    let assemble_out = dir.path().join("assemble-out.mp4");
    m.execute(
        mediacogs::Video::from_iter([primary.as_path()])
            .clip_audio(ClipAudio::Muted)
            .mp4(&assemble_clean),
    )
    .await
    .unwrap();
    m.execute(
        mediacogs::Video::from_iter([primary.as_path()])
            .clip_audio(ClipAudio::Muted)
            .layer(Layer::image(&mark).opacity(0.))
            .layer(Layer::image(&mark).offset(100, 100))
            .mp4(&assemble_out),
    )
    .await
    .unwrap();
    assert_eq!(frames(&assemble_clean), frames(&assemble_out));

    let missing = dir.path().join("missing.png");
    let bad = dir.path().join("failed.mp4");
    let err = m
        .execute(
            mediacogs::Video::from_iter([primary.as_path()])
                .timing(ClipTiming::Duration)
                .layer(Layer::image(&missing).opacity(0.))
                .mp4(&bad),
        )
        .await
        .unwrap_err();
    assert_eq!(err.diagnostic().unwrap().input_index, Some(1));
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
        mediacogs::Video::from_iter([first.as_path(), second.as_path(), unused.as_path()])
            .limit(std::time::Duration::from_secs(1))
            .clip_audio(ClipAudio::Replace(&soundtrack))
            .layer(Layer::image(&mark).blend(Blend::Screen))
            .mp4(&out),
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
            mediacogs::Video::from_iter([first.as_path(), second.as_path(), unused.as_path()])
                .limit(std::time::Duration::from_secs(1))
                .clip_audio(ClipAudio::Replace(&soundtrack))
                .layer(Layer::image(&missing).blend(Blend::Screen))
                .mp4(&bad),
        )
        .await
        .unwrap_err();
    assert_eq!(err.diagnostic().unwrap().input_index, Some(4));
    assert!(!bad.exists());
}

#[tokio::test]
async fn measured_text_boxes_and_procedural_layers_share_bounds_and_preserve_alpha() {
    let image = ImageProcessor::new();
    let title = "नई दिल्ली • New Delhi";
    let layout = TextBox::tight()
        .font_size(28)
        .padding(10, 8)
        .outline([0, 0, 0, 255], 2)
        .shadow([0, 0, 0, 180], (2, 4), 2);
    let measured = image
        .execute(Text::new(title, layout).measure())
        .await
        .unwrap();
    let rendered = render_text(title, layout).await;
    let png = image::load_from_memory(&rendered).unwrap();
    assert_eq!(measured, Canvas::new(png.width(), png.height()));
    let mut panel = Vec::new();
    image
        .execute(
            mediacogs::Image::blank(measured)
                .layer(Layer::color([10, 30, 50, 170]).radius(8))
                .layer(Layer::text(title, layout))
                .png()
                .to_buffer(&mut panel),
        )
        .await
        .unwrap();
    let pixels = image::load_from_memory(&panel).unwrap().into_rgba8();
    assert_eq!(pixels[(0, 0)][3], 0);
    assert_eq!(pixels[(pixels.width() / 2, 0)].0, [10, 30, 50, 170]);
    assert!(pixels.pixels().any(|p| p[3] == 255));
    image
        .execute(
            mediacogs::Image::blank(Canvas::new(3, 3))
                .layer(Layer::gradient(Gradient::linear(
                    [255, 0, 0, 0],
                    [0, 0, 255, 255],
                    0.,
                )))
                .png()
                .to_buffer(&mut panel),
        )
        .await
        .unwrap();
    let pixels = image::load_from_memory(&panel).unwrap().into_rgba8();
    assert_eq!(pixels[(1, 1)].0, [0, 0, 255, 128]);
    assert_eq!(pixels[(2, 1)].0, [0, 0, 255, 255]);
    image
        .execute(
            mediacogs::Image::blank(Canvas::new(3, 3))
                .layer(Layer::gradient(Gradient::radial(
                    [1, 2, 3, 255],
                    [4, 5, 6, 255],
                )))
                .png()
                .to_buffer(&mut panel),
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
        Layer::color([0; 4]).radius(2),
    ] {
        let error = image
            .execute(
                mediacogs::Image::blank(Canvas::new(3, 3))
                    .layer(layer)
                    .png()
                    .to_buffer(&mut panel),
            )
            .await
            .unwrap_err();
        assert_eq!(error.diagnostic().unwrap().input_index, Some(1));
        assert_eq!(panel, original);
    }
}
#[tokio::test]
async fn fixed_text_distinguishes_alignment_placement_and_overflow() {
    let image = ImageProcessor::new();
    let layout = TextBox::fixed(180, 44)
        .font_size(68)
        .align(Anchor::BottomRight);
    assert!(
        image
            .execute(Text::new("Delhi", layout).measure())
            .await
            .is_err()
    );
    for overflow in [TextOverflow::Shrink { min_size: 12 }, TextOverflow::Clip] {
        let style = layout.overflow(overflow);
        assert_eq!(
            image
                .execute(Text::new("Delhi", style).measure())
                .await
                .unwrap(),
            Canvas::new(180, 44)
        );
        let pixels = image::load_from_memory(&render_text("Delhi", style).await)
            .unwrap()
            .into_rgba8();
        assert!(pixels.pixels().any(|p| p[3] > 0));
        assert_eq!(pixels.dimensions(), (180, 44));
    }
    let mut out = Vec::new();
    let relative = TextBox::fixed(Size::width_percent(50.), Size::height_percent(50.))
        .align(Anchor::BottomRight)
        .font_size(Size::height_percent(50.));
    image
        .execute(
            mediacogs::Image::blank(Canvas::new(200, 100))
                .layer(Layer::text("A", relative).anchor(Anchor::BottomLeft))
                .png()
                .to_buffer(&mut out),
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
    let m = mediacogs::MediaProcessor::system().await.unwrap();
    let out = path("mixed.mp4");
    m.execute(
        mediacogs::Video::new()
            .append(mediacogs::video::Clip::Still(mediacogs::video::Still::new(
                &first, 18,
            )))
            .join(
                Transition::dissolve(6),
                mediacogs::video::Clip::Video(mediacogs::video::VideoClip::new(&green)),
            )
            .join(
                Transition::dissolve(6),
                mediacogs::video::Clip::Still(mediacogs::video::Still::new(&bytes, 12)),
            )
            .layer(
                Layer::color([255; 4])
                    .sizing(mediacogs::layer::Sizing::Fit(Fit::cover(8, 8)))
                    .during(10..22),
            )
            .mp4(&out),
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
        mediacogs::Video::from_iter([
            mediacogs::video::Clip::Still(mediacogs::video::Still::new(&first, 1)),
            mediacogs::video::Clip::Still(mediacogs::video::Still::new(&bytes, 3)),
            mediacogs::video::Clip::Still(mediacogs::video::Still::new(&first, 5)),
        ])
        .fps(30)
        .mp4(&slides),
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
        mediacogs::video::Clip::Still(mediacogs::video::Still::new(&bytes, 0)),
        mediacogs::video::Clip::Video(
            mediacogs::video::VideoClip::new(&green)
                .pan_zoom(Rect::new(0, 0, 0, 64), Rect::new(0, 0, 64, 64)),
        ),
    ] {
        let request = mediacogs::Video::from_iter([
            mediacogs::video::Clip::Still(mediacogs::video::Still::new(&first, 30)),
            invalid,
        ]);
        for request in [
            request.clone().limit(std::time::Duration::from_secs(1)),
            request,
        ] {
            let error = m.execute(request.mp4(&failed)).await.unwrap_err();
            assert_eq!(error.diagnostic().unwrap().input_index, Some(1));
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
    let m = mediacogs::MediaProcessor::system().await.unwrap();
    m.execute(
        mediacogs::Video::from_iter([&primary])
            .clip_audio(ClipAudio::Muted)
            .layer(
                Layer::video(&moving, 0)
                    .sizing(mediacogs::layer::Sizing::Parent(Framing::Cover))
                    .radius(20),
            )
            .mp4(&result),
    )
    .await
    .unwrap();
    let rgb = frames(&result);
    assert!(rgb[0] < 10 && rgb[(64 * 32 + 32) * 3] > 245);
    assert!(
        m.execute(mediacogs::inspect::ProbeMedia::new(&result))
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
    let m = mediacogs::MediaProcessor::system().await.unwrap();
    // Each half-second clip rounds to 15 frames at 29 fps. The 28-frame
    // result ends at round(28 * 48000 / 29), independent of the two cuts.
    let total = (28 * 48_000 + 14) / 29;
    let score = |end| {
        AudioMix::from_iter([
            AudioClip::new(&music).trim(AudioTime::Samples(0)..AudioTime::Samples(end))
        ])
    };
    let bad = score(total + 1);
    let good = score(total);
    let plan = |mix| {
        mediacogs::Video::new()
            .append(&source)
            .join(Transition::dissolve(2), &source)
            .fps(29)
            .timing(ClipTiming::Duration)
            .clip_audio(ClipAudio::Replace(&music))
            .soundtrack(mix)
    };
    let err = m.execute(plan(&bad).mp4(&invalid)).await.unwrap_err();
    assert_eq!(err.diagnostic().unwrap().input_index, Some(3));
    assert!(!invalid.exists());
    m.execute(plan(&good).mp4(&result)).await.unwrap();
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
    let m = mediacogs::MediaProcessor::system().await.unwrap();
    m.execute(
        mediacogs::Video::from_iter([mediacogs::video::Clip::Still(mediacogs::video::Still::new(
            &png, 1,
        ))])
        .mp4(&single),
    )
    .await
    .unwrap();
    m.execute(
        mediacogs::Video::from_iter([&single, &single, &single])
            .layer(Layer::color([255; 4]).sizing(mediacogs::layer::Sizing::Fit(Fit::cover(8, 8))))
            .mp4(&assembled),
    )
    .await
    .unwrap();
    let metadata = m
        .execute(mediacogs::inspect::MeasurePictureTiming::new(&assembled))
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
    let layout = TextBox::tight().font(Font::bytes(&font));
    let expected = render_text("Delhi", layout.weight(700).font_style(FontStyle::Italic)).await;
    for style in [
        layout,
        layout.font(Font::file(&file)),
        layout.weight(700),
        layout.font_style(FontStyle::Italic),
    ] {
        assert_eq!(render_text("Delhi", style).await, expected);
    }
    for style in [
        layout.weight(400),
        layout.font_style(FontStyle::Normal),
        layout.weight(0),
    ] {
        let mut out = vec![42];
        let error = ImageProcessor::new()
            .execute(
                mediacogs::Text::new("Delhi", style)
                    .png()
                    .to_buffer(&mut out),
            )
            .await
            .unwrap_err();
        assert_eq!(error.diagnostic().unwrap().issue, Issue::InvalidRequest);
        assert_eq!(out, [42]);
    }
}

#[tokio::test]
async fn measured_wide_text_is_reusable_on_a_blank_or_fitted_still() {
    let images = ImageProcessor::new();
    for (width, height) in [(4200, 80), (80, 8192), (8192, 80)] {
        let layout = TextBox::fixed(width, height).font_size(20);
        let canvas = images
            .execute(Text::new("Delhi", layout).measure())
            .await
            .unwrap();
        assert_eq!(canvas, Canvas::new(width, height));
        let title = render_text("Delhi", layout).await;
        let mut output = Vec::new();
        images
            .execute(
                mediacogs::Image::blank(canvas)
                    .layer(
                        Layer::color([10, 20, 30, 255])
                            .sizing(mediacogs::layer::Sizing::Fit(Fit::cover(width, height))),
                    )
                    .layer(Layer::text("Delhi", layout))
                    .png()
                    .to_buffer(&mut output),
            )
            .await
            .unwrap();
        let pixels = image::load_from_memory(&output).unwrap().to_rgba8();
        assert_eq!(pixels.dimensions(), (width, height));
        assert_eq!(pixels[(width - 1, height - 1)].0, [10, 20, 30, 255]);
        assert!(pixels.pixels().any(|p| p[0] > 200));
        images
            .execute(
                mediacogs::Image::open(&title)
                    .fit(Fit::contain(width, height))
                    .png()
                    .to_buffer(&mut output),
            )
            .await
            .unwrap();
        assert_eq!(output, title);
        let relative =
            TextBox::fixed(Size::width_percent(100.0), Size::height_percent(100.0)).font_size(20);
        images
            .execute(
                mediacogs::Image::blank(canvas)
                    .layer(
                        Layer::image(&title)
                            .sizing(mediacogs::layer::Sizing::Width(Size::width_percent(100.0))),
                    )
                    .layer(Layer::text("Delhi", relative))
                    .png()
                    .to_buffer(&mut output),
            )
            .await
            .unwrap();
    }
    // The outer dimensions fit, but the effects buffer exceeds the allocation budget.
    let padded = TextBox::tight().padding(3900, 3900);
    let mut out = vec![7];
    assert!(
        images
            .execute(Text::new("A", padded).measure())
            .await
            .is_err()
    );
    assert!(
        images
            .execute(mediacogs::Text::new("A", padded).png().to_buffer(&mut out))
            .await
            .is_err()
    );
    assert_eq!(out, [7]);
    for width in [0, 8193] {
        let mut out = vec![7];
        assert!(
            images
                .execute(Text::new("Delhi", TextBox::fixed(width, 80)).measure())
                .await
                .is_err()
        );
        assert!(
            images
                .execute(
                    mediacogs::Image::blank(Canvas::new(width, 80))
                        .png()
                        .to_buffer(&mut out)
                )
                .await
                .is_err()
        );
        assert_eq!(out, [7]);
    }
}

#[tokio::test]
#[ignore = "requires local FFmpeg and ffprobe"]
async fn real_unmixed_replacement_keeps_its_sample_rate_and_layout() {
    use mediacogs::inspect::ProbeMedia;
    let dir = tempfile::tempdir().unwrap();
    let primary = dir.path().join("picture.mp4");
    clip(
        &primary,
        "color=red:s=64x64:r=24",
        Some("sine=f=880:r=48000"),
        "1",
    );
    let media = mediacogs::MediaProcessor::system().await.unwrap();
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
            .execute(
                mediacogs::Video::from_iter([&primary])
                    .clip_audio(ClipAudio::Replace(&audio))
                    .mp4(&output),
            )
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
                    mediacogs::Video::from_iter([&primary])
                        .clip_audio(ClipAudio::Replace(&audio))
                        .soundtrack(&AudioMix::from_iter([AudioClip::new(&audio)
                            .trim(AudioTime::Samples(0)..AudioTime::Samples(12000))]))
                        .mp4(&mix),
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
    use mediacogs::video::Effect;
    let dir = tempfile::tempdir().unwrap();
    let primary = dir.path().join("primary.mp4");
    clip(
        &primary,
        "color=red:s=64x64:r=24",
        Some("sine=f=440:r=48000"),
        "2",
    );
    let missing = dir.path().join("omitted.mp4");
    let media = mediacogs::MediaProcessor::system().await.unwrap();
    for timing in [ClipTiming::Duration, ClipTiming::Decoded] {
        let output = dir.path().join(format!("{timing:?}.mp4"));
        let clips = [
            mediacogs::video::Clip::Video(mediacogs::video::VideoClip::new(&primary)),
            mediacogs::video::Clip::Video(mediacogs::video::VideoClip::new(&missing)),
            mediacogs::video::Clip::Still(mediacogs::video::Still::new(&missing, 8)),
        ];
        media
            .execute(
                mediacogs::Video::from_iter(clips.clone())
                    .timing(timing)
                    .limit(std::time::Duration::from_secs(1))
                    .effect(Effect::FadeOut { frames: 3 })
                    .mp4(&output),
            )
            .await
            .unwrap();
        let rgb = frames(&output);
        assert_eq!(rgb.len(), 24 * 64 * 64 * 3);
        assert!(rgb[0] > 220 && rgb[23 * 64 * 64 * 3] < 10);
        let failed = dir.path().join("failed.mp4");
        let error = media
            .execute(
                mediacogs::Video::from_iter(clips)
                    .timing(timing)
                    .limit(std::time::Duration::from_secs(3))
                    .mp4(&failed),
            )
            .await
            .unwrap_err();
        assert_eq!(error.diagnostic().unwrap().input_index, Some(1));
        assert!(!failed.exists());
    }
}

#[cfg(unix)]
#[tokio::test]
#[ignore = "requires local FFmpeg and ffprobe"]
async fn combined_analysis_and_staged_verification_share_tool_passes() {
    use mediacogs::inspect::*;
    use std::time::Duration;
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("source.mp4");
    clip(
        &src,
        "testsrc2=s=96x64:r=24",
        Some("sine=r=48000:f=440"),
        "1",
    );
    let media = recording_processor(dir.path()).await;
    let trace =
        |tool: &str| std::fs::read_to_string(dir.path().join(format!("{tool}-commands"))).unwrap();
    let initial = trace("ffmpeg").len();
    let picture = media
        .execute(
            InspectVideo::new(&src)
                .fps(24)
                .scene_changes(0.01)
                .black_frames(0.04, 2)
                .frozen_frames(0.01, 2)
                .motion(6),
        )
        .await
        .unwrap();
    let raw = trace("ffmpeg");
    assert_eq!(raw[initial..].matches("scale=32:18").count(), 1);
    assert_eq!(
        picture.scene_changes.unwrap(),
        media
            .execute(DetectSceneChanges::new(&src, 24, 0.01))
            .await
            .unwrap()
    );
    assert_eq!(
        picture.black_frames.unwrap(),
        media
            .execute(DetectBlackFrames::new(&src, 24, 0.04, 2))
            .await
            .unwrap()
    );
    assert_eq!(
        picture.frozen_frames.unwrap(),
        media
            .execute(DetectFrozenFrames::new(&src, 24, 0.01, 2))
            .await
            .unwrap()
    );
    assert_eq!(
        picture.motion.unwrap(),
        media
            .execute(MeasureMotion::new(&src, 24, 6))
            .await
            .unwrap()
    );

    let initial = trace("ffmpeg").len();
    let min = Duration::from_millis(20);
    let audio = media
        .execute(
            InspectAudio::new(&src)
                .silence(-45., min)
                .waveform(10)
                .loudness(),
        )
        .await
        .unwrap();
    let raw = trace("ffmpeg");
    assert_eq!(
        raw[initial..].matches("atrim=end_sample=14400001").count(),
        1
    );
    assert_eq!(raw[initial..].matches("ebur128=").count(), 1);
    assert_eq!(
        audio.waveform.unwrap(),
        media.execute(AudioWaveform::new(&src, 10)).await.unwrap()
    );
    assert_eq!(
        audio.silence.unwrap(),
        media
            .execute(DetectSilence::new(&src, -45., min))
            .await
            .unwrap()
    );
    assert_eq!(
        audio.loudness.unwrap(),
        media.execute(MeasureLoudness::new(&src)).await.unwrap()
    );

    let probe_start = trace("ffprobe").len();
    let out = dir.path().join("capped.mp4");
    let video = mediacogs::Video::new()
        .append(&src)
        .limit(Duration::from_millis(500));
    media.execute(video.mp4(&out).silent()).await.unwrap();
    let probes = trace("ffprobe");
    assert_eq!(
        probes[probe_start..]
            .lines()
            .filter(|arg| arg.contains("/.mediacogs-") && arg.ends_with("/result"))
            .count(),
        1
    );
}

#[cfg(unix)]
#[tokio::test]
#[ignore = "requires local FFmpeg and ffprobe"]
async fn silent_delivery_validates_mix_controls_without_opening_sound_sources() {
    use mediacogs::error::{ErrorKind, InputLocation, Publication};

    let dir = tempfile::tempdir().unwrap();
    let media = recording_processor(dir.path()).await;
    let picture = dir.path().join("picture.png");
    let sound = dir.path().join("missing.wav");
    let out = dir.path().join("silent.mp4");
    let commands = |tool: &str| std::fs::read(dir.path().join(format!("{tool}-commands"))).unwrap();
    let before = [commands("ffmpeg"), commands("ffprobe")];
    let bad = AudioMix::new().append(AudioClip::new(&sound).gain_db(f32::NAN));
    let video = mediacogs::Video::new()
        .append(mediacogs::video::Still::new(&picture, 2))
        .soundtrack(&bad);
    let failure = media.execute(video.mp4(&out).silent()).await.unwrap_err();
    assert_eq!(failure.kind(), ErrorKind::Validation);
    assert_eq!(failure.publication(), Publication::NotCommitted);
    assert_eq!(
        failure.diagnostic().unwrap().location,
        Some(InputLocation::AudioClip(0))
    );
    assert_eq!([commands("ffmpeg"), commands("ffprobe")], before);
    assert!(!out.exists());

    ImageProcessor::new()
        .execute(
            mediacogs::Image::blank(Canvas::new(32, 32))
                .png()
                .to_file(&picture),
        )
        .await
        .unwrap();
    let sound_plan = AudioMix::new().append(AudioClip::new(&sound));
    let video = mediacogs::Video::new()
        .append(mediacogs::video::Still::new(&picture, 2))
        .soundtrack(&sound_plan);
    media.execute(video.mp4(&out).silent()).await.unwrap();
    let report = media
        .execute(mediacogs::inspect::ProbeMedia::new(&out))
        .await
        .unwrap();
    assert!(report.audio().is_none());
    assert!(
        ![commands("ffmpeg"), commands("ffprobe")]
            .concat()
            .windows(b"missing.wav".len())
            .any(|part| part == b"missing.wav")
    );
}

#[cfg(unix)]
#[tokio::test]
#[ignore = "requires local FFmpeg and ffprobe"]
async fn subtitle_structure_is_checked_before_media_is_opened() {
    use mediacogs::{
        Video,
        error::{ErrorKind, InputLocation, Publication},
        subtitle::{Cue, SubtitleTrack},
    };

    let dir = tempfile::tempdir().unwrap();
    let media = recording_processor(dir.path()).await;
    let path = dir.path().join("missing.mp4");
    let dst = dir.path().join("out.mp4");
    let traces = || {
        ["ffmpeg-commands", "ffprobe-commands"]
            .map(|tool| std::fs::read(dir.path().join(tool)).unwrap())
    };
    let before = traces();
    let cues = [Cue::new(0..4, "First"), Cue::new(3..6, "Second")];
    let burned = Video::new()
        .append(&path)
        .layer(Layer::subtitles(&cues, TextBox::tight()));
    let selectable = Video::new()
        .append(&path)
        .subtitle_track(SubtitleTrack::new("eng", &[]));
    for (video, location) in [
        (burned, InputLocation::Cue { layer: 0, cue: 1 }),
        (selectable, InputLocation::SubtitleTrack(0)),
    ] {
        let error = media.execute(video.mp4(&dst)).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Validation);
        assert_eq!(error.publication(), Publication::NotCommitted);
        assert_eq!(error.diagnostic().unwrap().location, Some(location));
    }
    assert_eq!(traces(), before);
    assert!(!dst.exists());
}
