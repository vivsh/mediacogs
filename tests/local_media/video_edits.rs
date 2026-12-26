use super::*;
use ::image::{ImageFormat, Rgba, RgbaImage};
use std::io::Cursor;

fn png(pixels: RgbaImage) -> Vec<u8> {
    let mut buffer = Cursor::new(Vec::new());
    ::image::DynamicImage::ImageRgba8(pixels)
        .write_to(&mut buffer, ImageFormat::Png)
        .unwrap();
    buffer.into_inner()
}

/// Reads decoded frames without FFmpeg duplicating or dropping presentation timestamps.
async fn rgb(path: &Path) -> Vec<u8> {
    fixture(
        Command::new("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(path)
            .args([
                "-map",
                "0:v:0",
                "-fps_mode",
                "passthrough",
                "-pix_fmt",
                "rgb24",
                "-f",
                "rawvideo",
                "-",
            ]),
    )
    .await
}

/// Makes a constant-color clip at the specified native cadence.
async fn color_clip(path: &Path, color: &str, fps: u32, frames: u32) {
    fixture(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                &format!("color={color}:s=64x48:r={fps}"),
                "-frames:v",
                &frames.to_string(),
                "-c:v",
                "libx264",
            ])
            .arg(path),
    )
    .await;
}

fn pixel(frame: &[u8], x: usize, y: usize) -> &[u8] {
    &frame[(64 * y + x) * 3..][..3]
}

/// Decoded frames follow both endpoint crops and the interpolated midpoint while overlays stay fixed.
#[tokio::test]
#[ignore = "requires FFmpeg and ffprobe"]
async fn pan_zoom_endpoints_and_overlays() {
    let dir = tempfile::tempdir().unwrap();
    let source = png(RgbaImage::from_fn(128, 96, |x, y| {
        Rgba([(x + 16) as u8, (y * 2 + 16) as u8, (x + y + 16) as u8, 255])
    }));
    let logo = png(RgbaImage::from_pixel(12, 12, Rgba([0, 0, 255, 255])));
    let timed = png(RgbaImage::from_pixel(12, 12, Rgba([255, 255, 255, 255])));
    let video = dir.path().join("pan.mp4");
    let start = Rect::new(0, 0, 96, 72);
    let end = Rect::new(48, 24, 64, 48);
    let canvas = Canvas::new(64, 48);
    let r = mediacogs::MediaProcessor::system().await.unwrap();
    r.execute(
        mediacogs::Video::from_iter([mediacogs::video::Clip::Still(
            mediacogs::video::Still::new(&source, 3).pan_zoom(start, end),
        )])
        .framing(Framing::Cover)
        .fps(12)
        .canvas(canvas)
        .layer(Layer::image(&logo).anchor(Anchor::BottomRight))
        .layer(Layer::image(&timed).during(1..2))
        .mp4(&video),
    )
    .await
    .unwrap();
    let frames = rgb(&video).await;
    assert_eq!(frames.len(), 3 * 64 * 48 * 3);
    assert!(
        r.execute(ProbeMedia::new(&video))
            .await
            .unwrap()
            .audio()
            .is_none()
    );
    let mut still = Vec::new();
    for (i, crop) in [start, Rect::new(24, 12, 80, 60), end]
        .into_iter()
        .enumerate()
    {
        ImageProcessor::new()
            .execute(
                mediacogs::Image::open(&source)
                    .crop(crop)
                    .fit(Fit::new(canvas, Framing::Cover))
                    .png()
                    .to_buffer(&mut still),
            )
            .await
            .unwrap();
        let reference = ::image::load_from_memory(&still).unwrap().into_rgb8();
        let frame = &frames[i * 64 * 48 * 3..][..64 * 48 * 3];
        for (x, y) in [(16, 12), (44, 26)] {
            let expected = reference[(x as u32, y as u32)].0;
            let actual = pixel(frame, x, y);
            assert!(
                actual.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 6),
                "frame {i} at {x},{y}: expected {expected:?}, got {actual:?}"
            );
        }
        assert!(pixel(frame, 58, 42)[2] > 200, "pinned overlay in frame {i}");
        assert_eq!(pixel(frame, 5, 5).iter().all(|&c| c > 220), i == 1);
    }
    let timing = r.execute(MeasurePictureTiming::new(&video)).await.unwrap();
    assert!(timing.duration.abs_diff(Duration::from_millis(250)) < Duration::from_micros(3));
}

/// A one-frame hold works from a file and distinct crops fail before publication.
#[tokio::test]
#[ignore = "requires FFmpeg and ffprobe"]
async fn still_clip_single_frame_hold_and_invalid_moves() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.png");
    RgbaImage::from_pixel(64, 48, Rgba([25, 75, 130, 255]))
        .save(&source)
        .unwrap();
    let output = dir.path().join("hold.mp4");
    let r = mediacogs::MediaProcessor::system().await.unwrap();
    let crop = Rect::new(0, 0, 64, 48);
    r.execute(
        mediacogs::Video::from_iter([mediacogs::video::Clip::Still(
            mediacogs::video::Still::new(&source, 1).pan_zoom(crop, crop),
        )])
        .framing(Framing::Cover)
        .mp4(&output),
    )
    .await
    .unwrap();
    assert_eq!(rgb(&output).await.len(), 64 * 48 * 3);
    let invalid = dir.path().join("invalid.mp4");
    for (frames, end) in [
        (1, Rect::new(8, 6, 48, 36)),
        (2, Rect::new(40, 28, 48, 36)),
        (2, Rect::new(8, 6, 48, 32)),
    ] {
        let error = r
            .execute(
                mediacogs::Video::from_iter([mediacogs::video::Clip::Still(
                    mediacogs::video::Still::new(&source, frames).pan_zoom(crop, end),
                )])
                .framing(Framing::Cover)
                .mp4(&invalid),
            )
            .await
            .unwrap_err();
        assert_eq!(error.diagnostic().unwrap().issue, Issue::InvalidRequest);
        assert!(!invalid.exists());
    }
}

/// A full-length dissolve shortens the picture by exactly the overlap and fades also affect overlays.
#[tokio::test]
#[ignore = "requires FFmpeg and ffprobe"]
async fn dissolve_fades_overlays_and_soundtrack_share_output_clock() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (dir.path().join("a.mp4"), dir.path().join("b.mp4"));
    color_clip(&a, "red", 24, 96).await;
    color_clip(&b, "blue", 24, 96).await;
    let audio = dir.path().join("score.wav");
    fixture(
        Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", "sine=d=8:r=48000"])
            .arg(&audio),
    )
    .await;
    let logo = png(RgbaImage::from_pixel(12, 12, Rgba([0, 255, 0, 255])));
    let output = dir.path().join("edited.mp4");
    let r = mediacogs::MediaProcessor::system().await.unwrap();
    let plan = mediacogs::Video::new()
        .append(a.as_path())
        .join(Transition::dissolve(12), b.as_path())
        .effect(Effect::FadeIn { frames: 8 })
        .effect(Effect::FadeOut { frames: 8 })
        .clip_audio(mediacogs::video::ClipAudio::Replace(&audio))
        .layer(Layer::image(&logo).during(90..92));
    tokio::time::timeout(Duration::from_secs(60), r.execute(plan.mp4(&output)))
        .await
        .expect("a long soundtrack must stop at the end of the edited picture")
        .unwrap();
    let frames = rgb(&output).await;
    assert_eq!(frames.len(), 180 * 64 * 48 * 3);
    let frame = |n: usize| &frames[n * 64 * 48 * 3..][..64 * 48 * 3];
    assert!(frame(0).iter().all(|&c| c < 12));
    assert!(frame(179).iter().all(|&c| c < 12));
    assert!(pixel(frame(7), 32, 24)[0] > 220);
    assert!(pixel(frame(172), 32, 24)[2] > 220);
    let first = pixel(frame(84), 32, 24);
    let last = pixel(frame(95), 32, 24);
    assert!(first[0] > 180 && first[2] > 5, "first overlap: {first:?}");
    assert!(last[2] > 180 && last[0] > 5, "last overlap: {last:?}");
    assert!(pixel(frame(96), 32, 24)[0] < 15, "pure blue after dissolve");
    assert!(pixel(frame(89), 5, 5)[1] < 35);
    assert!(pixel(frame(90), 5, 5)[1] > 200);
    assert!(pixel(frame(91), 5, 5)[1] > 200);
    assert!(pixel(frame(92), 5, 5)[1] < 35);
    let info = r.execute(ProbeMedia::new(&output)).await.unwrap();
    assert!(
        info.audio()
            .unwrap()
            .duration
            .unwrap()
            .abs_diff(Duration::from_millis(7500))
            < Duration::from_millis(45)
    );
}

/// Mixed input cadences, hard cuts, and one-frame overlaps form a single clean output timeline.
#[tokio::test]
#[ignore = "requires FFmpeg and ffprobe"]
async fn transitions_count_normalized_frames_at_multiple_boundaries() {
    let dir = tempfile::tempdir().unwrap();
    let colors = [
        ("red", 12, 2),
        ("white", 24, 4),
        ("black", 24, 4),
        ("blue", 24, 1),
    ];
    let mut clips = Vec::new();
    for (color, fps, count) in colors {
        let clip = dir.path().join(format!("{color}.mp4"));
        color_clip(&clip, color, fps, count).await;
        clips.push(clip);
    }
    let paths: Vec<_> = clips.iter().map(|p| p.as_path()).collect();
    let output = dir.path().join("edited.mp4");
    let r = mediacogs::MediaProcessor::system().await.unwrap();
    r.execute(
        paths
            .iter()
            .copied()
            .enumerate()
            .fold(mediacogs::Video::new(), |video, (i, clip)| match i {
                1 => video.join(Transition::dissolve(1), clip),
                3 => video.join(Transition::dissolve(1), clip),
                _ => video.append(clip),
            })
            .clip_audio(mediacogs::video::ClipAudio::Muted)
            .mp4(&output),
    )
    .await
    .unwrap();
    let frames = rgb(&output).await;
    assert_eq!(frames.len(), 11 * 64 * 48 * 3);
    let sample = |n: usize| pixel(&frames[n * 64 * 48 * 3..], 32, 24);
    assert!(sample(2)[0] > 230 && sample(2)[1] < 30);
    assert!((80..180).contains(&sample(3)[1]));
    assert!(sample(4).iter().all(|&c| c > 225));
    assert!(sample(7).iter().all(|&c| c < 15));
    assert!((85..175).contains(&sample(10)[2]));

    let rejected = dir.path().join("invalid.mp4");
    let error = r
        .execute(
            (paths)
                .into_iter()
                .enumerate()
                .fold(mediacogs::Video::new(), |video, (i, clip)| match i {
                    1 => video.join(Transition::dissolve(3), clip),
                    2 => video.join(Transition::dissolve(2), clip),
                    _ => video.append(clip),
                })
                .clip_audio(mediacogs::video::ClipAudio::Muted)
                .mp4(&rejected),
        )
        .await
        .unwrap_err();
    assert_eq!(error.diagnostic().unwrap().input_index, Some(1));
    assert!(!rejected.exists());
}

/// A one-frame fade blacks out the last visible frame of a capped output, including an overlay.
#[tokio::test]
#[ignore = "requires FFmpeg and ffprobe"]
async fn fade_uses_the_capped_timeline_after_overlays() {
    let dir = tempfile::tempdir().unwrap();
    let clip = dir.path().join("clip.mp4");
    color_clip(&clip, "white", 24, 48).await;
    let logo = png(RgbaImage::from_pixel(12, 12, Rgba([255, 0, 0, 255])));
    let output = dir.path().join("capped.mp4");
    let r = mediacogs::MediaProcessor::system().await.unwrap();
    r.execute(
        mediacogs::Video::from_iter([clip.as_path()])
            .clip_audio(mediacogs::video::ClipAudio::Muted)
            .limit(std::time::Duration::from_secs(1))
            .layer(Layer::image(&logo))
            .effect(Effect::FadeOut { frames: 1 })
            .mp4(&output),
    )
    .await
    .unwrap();
    let frames = rgb(&output).await;
    assert_eq!(frames.len(), 24 * 64 * 48 * 3);
    let preceding = &frames[22 * 64 * 48 * 3..][..64 * 48 * 3];
    assert!(pixel(preceding, 5, 5)[0] > 220 && pixel(preceding, 5, 5)[1] < 30);
    assert!(frames[23 * 64 * 48 * 3..].iter().all(|&c| c < 15));
}
