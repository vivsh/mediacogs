#![cfg(feature = "ffmpeg")]
use mediacogs::*;
use std::{
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
fn tool(args: &[&str]) -> Vec<u8> {
    let out = Command::new("ffmpeg")
        .args(["-v", "error"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}
fn fixture(dir: &Path) -> PathBuf {
    let p = dir.join("source.mp4");
    tool(&[
        "-f",
        "lavfi",
        "-i",
        "nullsrc=s=64x64:r=12:d=1,geq=lum='16+18*N':cb=128:cr=128",
        "-f",
        "lavfi",
        "-i",
        "sine=f=660:r=48000:d=1",
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        p.to_str().unwrap(),
    ]);
    p
}
fn pixels(p: &Path) -> Vec<u8> {
    tool(&[
        "-i",
        p.to_str().unwrap(),
        "-vf",
        "scale=1:1:flags=area",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "gray",
        "-",
    ])
}
async fn run(m: &MediaProcessor, req: RenderVideo<'_>) {
    if let Err(e) = m.execute(req).await {
        panic!("{e:?} {:?}", e.local_media().and_then(|d| d.stderr()))
    }
}
#[tokio::test]
#[ignore = "uses FFmpeg"]
async fn numbered_playback() {
    let d = tempfile::tempdir().unwrap();
    let src = fixture(d.path());
    let orig = pixels(&src);
    let p = MediaProcessorOptions::default().create().await.unwrap();
    for (i, (mode, want)) in [
        (Playback::Original, vec![2, 3, 4, 5]),
        (Playback::Reverse, vec![5, 4, 3, 2]),
        (Playback::Repeat { frames: 7 }, vec![2, 3, 4, 5, 2, 3, 4]),
        (
            Playback::Freeze {
                at: 1,
                extra_frames: 2,
            },
            vec![2, 3, 3, 3, 4, 5],
        ),
        (
            Playback::PingPong { frames: 9 },
            vec![2, 3, 4, 5, 4, 3, 2, 3, 4],
        ),
        (Playback::Fit { frames: 8 }, vec![2, 2, 3, 3, 4, 4, 5, 5]),
        (Playback::Speed { factor: 2. }, vec![2, 4]),
        (
            Playback::Seamless {
                frames: 6,
                overlap_frames: 1,
            },
            vec![3, 4, 3, 3, 4, 3],
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let out = d.path().join(format!("{i}.mp4"));
        run(
            &p,
            RenderVideo::new(
                [Clip::video(&src).with_trim(2..6).with_playback(mode)],
                &out,
            )
            .with_fps(12),
        )
        .await;
        let values = pixels(&out);
        assert_eq!(values.len(), want.len(), "{mode:?}");
        for (v, id) in values.iter().zip(want) {
            assert!(
                v.abs_diff(orig[id])
                    <= if matches!(mode, Playback::Seamless { .. }) {
                        13
                    } else {
                        5
                    },
                "{mode:?} {values:?} {orig:?}"
            )
        }
        let audio = p
            .execute(AudioDuration::new(&out).with_basis(DurationBasis::StreamOrContainer))
            .await
            .unwrap();
        assert!(
            audio.abs_diff(Duration::from_secs_f64(values.len() as f64 / 12.))
                < Duration::from_millis(25),
            "{mode:?}"
        );
    }
}
#[tokio::test]
#[ignore = "uses FFmpeg"]
async fn sound_mix() {
    let d = tempfile::tempdir().unwrap();
    let src = fixture(d.path());
    let p = MediaProcessorOptions::default().create().await.unwrap();
    let ms = Duration::from_millis;
    let a = AudioClip::new(&src)
        .with_trim(ms(100)..ms(500))
        .with_fade_in(ms(20))
        .with_effect(AudioEffect::HighPass { hz: 50 });
    let b = AudioClip::new(&src)
        .with_trim(ms(0)..ms(200))
        .with_loop_for(ms(500))
        .with_fade_out(ms(50));
    let mix = AudioMix::new([a, b])
        .with_transition_after(0, AudioTransition::crossfade(ms(100)))
        .with_clip_at(ms(600), AudioClip::new(&src).with_max_duration(ms(200)))
        .with_effect(AudioEffect::Limiter { peak_db: -1. });
    let wav = d.path().join("out.wav");
    p.execute(RenderAudio::new(&mix, &wav)).await.unwrap();
    assert_eq!(
        p.execute(CountAudioSamples::new(&wav, 48000))
            .await
            .unwrap(),
        38400
    );
    run(
        &p,
        RenderVideo::new([&src], &d.path().join("mixed.mp4"))
            .with_audio(VideoAudio::Silent)
            .with_audio_mix(&mix),
    )
    .await;
}

#[tokio::test]
#[ignore = "uses FFmpeg"]
async fn animate_and_mask() {
    let d = tempfile::tempdir().unwrap();
    let src = fixture(d.path());
    let m = MediaProcessorOptions::default().create().await.unwrap();
    let moving = Layer::color([255, 0, 0, 255])
        .with_fit(Fit::contain(16, 16))
        .during(1..10)
        .with_motion(
            Motion::new()
                .with_offset_keys(&[(0, (0, 0)), (4, (20, 20)), (8, (40, 40))])
                .with_scale(1., 1.2)
                .with_rotation(0., 60.)
                .with_opacity(1., 0.8),
        );
    let out = d.path().join("out.mp4");
    run(
        &m,
        RenderVideo::new(
            [Clip::video(&src).with_pan_zoom(Rect::new(0, 0, 64, 64), Rect::new(8, 8, 48, 48))],
            &out,
        )
        .with_fps(12)
        .with_layer(moving),
    )
    .await;
    let rgb = tool(&[
        "-i",
        out.to_str().unwrap(),
        "-pix_fmt",
        "rgb24",
        "-f",
        "rawvideo",
        "-",
    ]);
    for (frame, xy) in [(1, 8), (5, 28), (9, 48)] {
        let i = (4096 * frame + xy * 65) * 3;
        assert!(
            rgb[i] > 180 && rgb[i + 1] < 90,
            "{frame} {:?}",
            &rgb[i..i + 3]
        );
    }
    let masked = d.path().join("masked.mp4");
    run(
        &m,
        RenderVideo::new([&src], &masked).with_fps(12).with_layer(
            Layer::color([255; 4]).with_mask(Mask::Video {
                path: &src,
                channel: MaskChannel::Luminance,
                offset_frames: 0,
            }),
        ),
    )
    .await;
    let gray = pixels(&masked);
    assert!(gray[0] < 10 && gray[6] > 150 && gray[11] > 240, "{gray:?}");
}
#[tokio::test]
#[ignore = "uses FFmpeg"]
async fn transitions_and_regions() {
    let d = tempfile::tempdir().unwrap();
    let src = fixture(d.path());
    let m = MediaProcessorOptions::default().create().await.unwrap();
    for (i, t) in [
        Transition::Slide {
            frames: 4,
            direction: Direction::Right,
        },
        Transition::Push {
            frames: 4,
            direction: Direction::Up,
        },
        Transition::Wipe {
            frames: 4,
            direction: Direction::Left,
        },
        Transition::FadeThrough {
            frames: 4,
            color: [255, 0, 0],
        },
    ]
    .into_iter()
    .enumerate()
    {
        let out = d.path().join(format!("join{i}"));
        run(
            &m,
            RenderVideo::new([&src, &src], &out)
                .with_fps(12)
                .with_transition_after(0, t)
                .with_effect_in(Rect::new(0, 0, 32, 32), Effect::Brightness { delta: 0.5 }),
        )
        .await;
        let rgb = tool(&[
            "-i",
            out.to_str().unwrap(),
            "-pix_fmt",
            "gray",
            "-f",
            "rawvideo",
            "-",
        ]);
        assert_eq!(rgb.len(), 4096 * 20);
        assert!(rgb[0] > 100 && rgb[60] < 8);
    }
}
#[test]
fn subtitle_interchange() {
    let c = TimedCue {
        time: Duration::from_millis(5)..Duration::from_millis(333),
        text: "नमस्ते\nहिन्दी".into(),
    };
    assert_eq!(c.at_fps(24).unwrap().frames, 1..8);
    for format in [SubtitleFormat::WebVtt, SubtitleFormat::Srt] {
        let txt = format.encode(std::slice::from_ref(&c)).unwrap();
        assert_eq!(format.parse(&txt).unwrap(), std::slice::from_ref(&c));
        assert!(format.parse("bad input").is_err());
    }
}
#[tokio::test]
#[ignore = "uses FFmpeg"]
async fn subtitles_and_review() {
    let d = tempfile::tempdir().unwrap();
    let src = fixture(d.path());
    let m = MediaProcessorOptions::default().create().await.unwrap();
    let parts = d.path().join("frames");
    let extract = || ExtractFrames::new(&src, &[0, 5, 11], &parts).with_fps(12);
    m.execute(extract()).await.unwrap();
    let first = parts.join("000000.png");
    let last = parts.join("000002.png");
    assert!(m.execute(CompareFrames::new(&first, &last)).await.unwrap()[0] > 210.);
    assert_eq!(
        m.execute(extract())
            .await
            .unwrap_err()
            .local_media()
            .unwrap()
            .issue,
        LocalIssue::TargetExists
    );
    let failed = d.path().join("bad");
    assert!(
        m.execute(ExtractFrames::new(&src, &[0, 1000], &failed))
            .await
            .is_err()
    );
    assert!(!failed.exists());
    let mut png = vec![];
    m.execute(ContactSheet::new(&src, &mut png).with_canvas(Canvas::exact(160, 90)))
        .await
        .unwrap();
    assert_eq!(image::load_from_memory(&png).unwrap().width(), 160);
    let out = d.path().join("burned.mp4");
    let cues = [Cue::new(1..4, "Hi"), Cue::new(6..10, "दिल्ली")];
    run(
        &m,
        RenderVideo::new([&src], &out).with_fps(12).with_layer(
            Layer::subtitles(TextBox::tight().with_font_size(18), &cues).at(Anchor::Center),
        ),
    )
    .await;
    let gray = tool(&[
        "-i",
        out.to_str().unwrap(),
        "-pix_fmt",
        "gray",
        "-f",
        "rawvideo",
        "-",
    ]);
    for (i, f) in gray.as_chunks::<4096>().0.iter().enumerate() {
        assert_eq!(
            f.iter().copied().max().unwrap() > 240,
            (1..4).contains(&i) || (6..10).contains(&i),
            "frame {i}"
        );
    }
    assert_eq!(
        m.execute(MeasureMotion::new(&src, 12, 3))
            .await
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        m.execute(DetectSceneChanges::new(&src, 12, 0.04))
            .await
            .unwrap()
            .len(),
        11
    );
    assert_eq!(
        m.execute(DetectBlackFrames::new(&src, 12, 0.02, 1))
            .await
            .unwrap(),
        vec![0..1]
    );
    assert!(
        m.execute(DetectFrozenFrames::new(&src, 12, 0.01, 2))
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        m.execute(MeasureLoudness::new(&src))
            .await
            .unwrap()
            .integrated_lufs
            .is_some()
    );
    assert_eq!(
        m.execute(AudioWaveform::new(&src, 20)).await.unwrap().len(),
        20
    );
    assert!(
        m.execute(DetectSilence::new(&src, -50., Duration::from_millis(100)))
            .await
            .unwrap()
            .is_empty()
    );
}
#[tokio::test]
#[ignore = "uses FFmpeg"]
async fn delivery() {
    let d = tempfile::tempdir().unwrap();
    let src = fixture(d.path());
    let p = MediaProcessorOptions::default().create().await.unwrap();
    let mut png = vec![];
    ImageProcessor
        .execute(RenderImage::blank(Canvas::exact(64, 64), &mut png))
        .await
        .unwrap();
    let timed = [TimedCue {
        time: Duration::ZERO..Duration::from_millis(200),
        text: "Hello Delhi".into(),
    }];
    let m = d.path().join("sub.mp4");
    run(
        &p,
        RenderVideo::new([&src], &m).with_subtitle_track("eng", &timed),
    )
    .await;
    assert_eq!(
        p.execute(ProbeMedia::new(&m)).await.unwrap().streams.len(),
        3
    );
    for (i, profile) in [
        VideoEncoding::PngSequence,
        VideoEncoding::ProRes { alpha: true },
        VideoEncoding::Vp9 {
            crf: 18,
            alpha: true,
        },
        VideoEncoding::Gif,
        VideoEncoding::H265 {
            crf: 20,
            preset: Preset::Fast,
        },
    ]
    .into_iter()
    .enumerate()
    {
        let out = d.path().join(format!("export{i}"));
        let layer = Layer::color([255, 0, 0, 255]).with_fit(Fit::contain(16, 16));
        run(
            &p,
            RenderVideo::new([Clip::image(&png, 5)], &out)
                .with_fps(10)
                .with_audio(VideoAudio::Silent)
                .with_layer(layer)
                .with_encoding(profile),
        )
        .await;
        if i == 0 {
            assert_eq!(out.read_dir().unwrap().count(), 5);
            let image = image::open(out.join("000000.png")).unwrap().into_rgba8();
            assert_eq!(image[(0, 0)][3], 255);
            assert_eq!(image[(40, 40)][3], 0);
        } else if i == 1 || i == 2 {
            let mut args = vec!["-v", "error"];
            if i == 2 {
                args.extend(["-c:v", "libvpx-vp9"]);
            }
            args.extend([
                "-i",
                out.to_str().unwrap(),
                "-vf",
                "alphaextract",
                "-pix_fmt",
                "gray",
                "-f",
                "rawvideo",
                "-",
            ]);
            let a = tool(&args);
            assert!(a[0] > 240 && a[40 * 64 + 40] < 8);
        }
    }
}

#[tokio::test]
#[cfg(feature = "testing")]
async fn inspect_shared_mix_and_directory_recovery() {
    use mediacogs::testing::{Fixture, Media, MediaMock};
    let root = tempfile::tempdir().unwrap();
    let src = Path::new("unavailable");
    let mix = AudioMix::default().with_clip_at(
        Duration::from_millis(50),
        AudioClip::new(src).with_gain_db(-8.),
    );
    let mock = MediaMock::builder()
        .media(
            Media::render_audio(Fixture::bytes(b"sound"))
                .matching("shared gain", |r| r.mix.placements()[0].1.gain_db == -8.),
        )
        .media(
            Media::render_video(Fixture::bytes(b"movie")).matching("same offset", |r| {
                r.audio_mix.unwrap().placements()[0].0
                    == AudioTime::Duration(Duration::from_millis(50))
            }),
        )
        .measure_motion(vec![0.1])
        .measure_loudness(Loudness {
            integrated_lufs: None,
            true_peak_db: None,
        })
        .extract_frames(vec![Fixture::bytes(b"a"), Fixture::bytes(b"b")])
        .build()
        .unwrap();
    mock.execute(RenderAudio::new(&mix, &root.path().join("score")))
        .await
        .unwrap();
    mock.execute(RenderVideo::new([src], &root.path().join("out")).with_audio_mix(&mix))
        .await
        .unwrap();
    assert_eq!(
        mock.execute(MeasureMotion::new(src, 30, 1)).await.unwrap(),
        [0.1]
    );
    assert_eq!(
        mock.execute(MeasureLoudness::new(src))
            .await
            .unwrap()
            .true_peak_db,
        None
    );
    let dest = root.path().join("frames");
    mock.execute(ExtractFrames::new(src, &[1, 2], &dest))
        .await
        .unwrap();
    mock.verify().unwrap();
    assert_eq!(std::fs::read(dest.join("000001.png")).unwrap(), b"b");
    let bad = MediaMock::builder()
        .extract_frames(vec![
            Fixture::bytes(b"x"),
            Fixture::file(root.path().join("missing")),
        ])
        .build()
        .unwrap();
    let absent = root.path().join("missingframes");
    assert!(
        bad.execute(ExtractFrames::new(src, &[0, 1], &absent))
            .await
            .is_err()
    );
    assert!(!absent.exists());
    assert!(bad.verify().is_err());
}
#[tokio::test]
#[ignore = "uses FFmpeg"]
async fn audio_processing_and_indeterminate_loudness() {
    let d = tempfile::tempdir().unwrap();
    let src = fixture(d.path());
    let p = MediaProcessorOptions::default().create().await.unwrap();
    let ms = Duration::from_millis;
    let ir = d.path().join("impulse.wav");
    tool(&[
        "-f",
        "lavfi",
        "-i",
        "aevalsrc=if(eq(n\\,0)\\,1\\,0):s=48000:d=0.1",
        ir.to_str().unwrap(),
    ]);
    let source = AudioClip::new(&src)
        .with_trim(ms(0)..ms(1000))
        .with_effect(AudioEffect::Tempo { factor: 1.25 })
        .with_effect(AudioEffect::Pitch { semitones: 3. })
        .with_effect(AudioEffect::Echo {
            delay: ms(15),
            decay: 0.2,
        })
        .with_effect(AudioEffect::LowPass { hz: 4000 })
        .with_effect(AudioEffect::Equalizer {
            hz: 900,
            q: 1.0,
            gain_db: 1.,
        })
        .with_effect(AudioEffect::Compressor {
            threshold_db: -15.,
            ratio: 2.,
            attack: ms(5),
            release: ms(30),
        })
        .with_effect(AudioEffect::Reverb {
            impulse: &ir,
            wet: 0.5,
        });
    let norm = AudioEffect::Normalize {
        lufs: -18.,
        true_peak_db: -1.,
    };
    let mix = AudioMix::new([source]).with_effect(norm);
    let wav = d.path().join("eq.wav");
    p.execute(RenderAudio::new(&mix, &wav)).await.unwrap();
    assert_eq!(
        p.execute(CountAudioSamples::new(&wav, 48000))
            .await
            .unwrap(),
        38400
    );
    let measured = p
        .execute(MeasureLoudness::new(&wav))
        .await
        .unwrap()
        .integrated_lufs
        .unwrap();
    assert!((measured + 18.).abs() < 1., "{measured}");
    let mp3 = d.path().join("compressed.mp3");
    p.execute(RenderAudio::new(&mix, &mp3).with_encoding(AudioEncoding::Mp3 { bitrate_kbps: 192 }))
        .await
        .unwrap();
    assert_eq!(
        p.execute(ProbeMedia::new(&mp3))
            .await
            .unwrap()
            .audio()
            .unwrap()
            .codec,
        "mp3"
    );
    let silence = d.path().join("silence.wav");
    tool(&[
        "-f",
        "lavfi",
        "-i",
        "anullsrc=r=48000:d=1",
        silence.to_str().unwrap(),
    ]);
    assert_eq!(
        p.execute(MeasureLoudness::new(&silence))
            .await
            .unwrap()
            .integrated_lufs,
        None
    );
    let bad = AudioMix::new([AudioClip::new(&silence).with_effect(norm)]);
    let out = d.path().join("unmeasured.mp4");
    let err = p
        .execute(RenderVideo::new([&src], &out).with_audio_mix(&bad))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("loudness"), "{err:?}");
    assert!(!out.exists());
}

#[tokio::test]
#[ignore = "uses FFmpeg"]
async fn animated_webp_requires_an_available_encoder() {
    let d = tempfile::tempdir().unwrap();
    let src = fixture(d.path());
    let p = MediaProcessorOptions::default().create().await.unwrap();
    let out = d.path().join("anim.webp");
    let result = p
        .execute(
            RenderVideo::new([&src], &out)
                .with_fps(10)
                .with_audio(VideoAudio::Silent)
                .with_encoding(VideoEncoding::AnimatedWebP),
        )
        .await;
    if String::from_utf8(tool(&["-encoders"]))
        .unwrap()
        .contains("libwebp_anim")
    {
        result.unwrap();
    } else {
        let err = result.unwrap_err();
        assert!(matches!(
            err.local_media().unwrap().issue,
            LocalIssue::IncompatibleBuild
        ));
        assert!(err.to_string().contains("libwebp_anim"));
        assert!(!out.exists());
    }
}

#[tokio::test]
#[ignore = "uses FFmpeg"]
async fn coverage_and_highlights_respect_local_clocks() {
    let dir = tempfile::tempdir().unwrap();
    let src = fixture(dir.path());
    let p = MediaProcessorOptions::default().create().await.unwrap();
    let dst = dir.path().join("movie.mp4");
    let mark = [Highlight {
        frames: 1..3,
        bytes: 0.."दिल्ली".len(),
        color: [255, 0, 0],
    }];
    let track = [Cue::new(0..4, "दिल्ली").with_highlights(&mark)];
    let title = Layer::subtitles(TextBox::tight().with_font_size(20), &track)
        .at(Anchor::Center)
        .during(3..7);
    run(
        &p,
        RenderVideo::new([&src], &dst)
            .with_fps(12)
            .with_layer(title)
            .with_layer(
                Layer::color([255; 4])
                    .with_fit(Fit::contain(16, 8))
                    .with_mask(Mask::Video {
                        path: &src,
                        channel: MaskChannel::Luminance,
                        offset_frames: 0,
                    })
                    .rotate_degrees(90.)
                    .during(8..12),
            ),
    )
    .await;
    let rgb = tool(&[
        "-i",
        dst.to_str().unwrap(),
        "-pix_fmt",
        "rgb24",
        "-f",
        "rawvideo",
        "-",
    ]);
    let red: Vec<_> = rgb
        .as_chunks::<{ 64 * 64 * 3 }>()
        .0
        .iter()
        .enumerate()
        .filter_map(|(i, f)| {
            f.as_chunks::<3>()
                .0
                .iter()
                .any(|c| c[0].saturating_sub(c[1]) > 80)
                .then_some(i)
        })
        .collect();
    assert_eq!(red, [4, 5]);
    let failed = dir.path().join("failed.mp4");
    let marks = [Highlight {
        frames: 1..3,
        bytes: 0..1,
        color: [0; 3],
    }];
    let bad = [Cue::new(0..4, "दिल्ली").with_highlights(&marks)];
    let error = p
        .execute(
            RenderVideo::new([&src], &failed).with_layer(Layer::subtitles(TextBox::tight(), &bad)),
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("cue 0"), "{error:?}");
    assert!(!failed.exists());
    let bad_layer = Layer::video(&src).with_mask(Mask::Video {
        path: &src,
        channel: MaskChannel::Luminance,
        offset_frames: 1,
    });
    let error = p
        .execute(RenderVideo::new([&src], &failed).with_layer(bad_layer))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("mask ends"), "{error:?}");
    assert!(!failed.exists());
}

#[tokio::test]
#[ignore = "uses FFmpeg"]
async fn seamless_audio_and_exact_endpoints() {
    let dir = tempfile::tempdir().unwrap();
    let src = fixture(dir.path());
    let p = MediaProcessorOptions::default().create().await.unwrap();
    let wav = dir.path().join("seamless.wav");
    let s = AudioTime::Samples;
    let track = AudioClip::new(&src)
        .with_trim(s(100)..s(4900))
        .with_seamless_loop(s(25123), s(1200));
    let mix = AudioMix::default().with_clip_at(s(490), track);
    p.execute(RenderAudio::new(&mix, &wav)).await.unwrap();
    assert_eq!(
        p.execute(CountAudioSamples::new(&wav, 48000))
            .await
            .unwrap(),
        25613
    );
    let pcm = tool(&["-i", wav.to_str().unwrap(), "-ac", "1", "-f", "s16le", "-"]);
    let wave: Vec<i16> = pcm
        .as_chunks::<2>()
        .0
        .iter()
        .map(|v| i16::from_le_bytes([v[0], v[1]]))
        .collect();
    assert!(wave[..490].iter().all(|v| v.abs() <= 1));
    for (x, y) in wave[490..].iter().zip(&wave[4090..]) {
        assert!(x.abs_diff(*y) <= 1);
    }
    let failed = dir.path().join("failed.wav");
    let bad = AudioMix::new([AudioClip::new(&src)
        .with_trim(s(0)..s(60))
        .with_seamless_loop(s(80), s(31))]);
    assert!(p.execute(RenderAudio::new(&bad, &failed)).await.is_err());
    assert!(!failed.exists());
}

#[tokio::test]
#[cfg(feature = "testing")]
async fn mock_png_sequence_never_replaces_an_existing_directory() {
    use mediacogs::testing::{Fixture, MediaMock};
    let dir = tempfile::tempdir().unwrap();
    let fixture = dir.path().join("frames");
    std::fs::create_dir(&fixture).unwrap();
    std::fs::write(fixture.join("000000.png"), b"one").unwrap();
    let target = dir.path().join("destination");
    let script = || {
        MediaMock::builder()
            .render_video(Fixture::file(&fixture))
            .build()
            .unwrap()
    };
    let request = || {
        RenderVideo::new([Clip::image(b"unused".as_slice(), 1)], &target)
            .with_encoding(VideoEncoding::PngSequence)
    };
    let (a, b) = (script(), script());
    let (x, y) = tokio::join!(a.execute(request()), b.execute(request()));
    let (winner, loser, err) = match (x, y) {
        (Ok(()), Err(e)) => (a, b, e),
        (Err(e), Ok(())) => (b, a, e),
        pair => panic!("expected one exclusive winner, got {pair:?}"),
    };
    winner.verify().unwrap();
    assert!(loser.verify().is_err());
    assert_eq!(err.local_media().unwrap().issue, LocalIssue::TargetExists);
    assert_eq!(std::fs::read(target.join("000000.png")).unwrap(), b"one");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[tokio::test]
#[ignore = "uses FFmpeg"]
async fn transparent_contain_and_webm_round_trip() {
    let d = tempfile::tempdir().unwrap();
    let p = MediaProcessorOptions::default().create().await.unwrap();
    let mut blank = vec![];
    ImageProcessor
        .execute(RenderImage::blank(Canvas::exact(64, 32), &mut blank))
        .await
        .unwrap();
    let tone = fixture(d.path());
    let mix = AudioMix::new([
        AudioClip::new(&tone).with_trim(AudioTime::Samples(0)..AudioTime::Samples(12000))
    ]);
    let webm = d.path().join("card.webm");
    run(
        &p,
        RenderVideo::new([Clip::image(&blank, 5)], &webm)
            .with_fps(10)
            .with_canvas(Canvas::exact(64, 64))
            .with_layer(
                Layer::color([255, 0, 0, 255])
                    .with_fit(Fit::contain(16, 16))
                    .at(Anchor::Center),
            )
            .with_audio_mix(&mix)
            .with_encoding(VideoEncoding::Vp9 {
                crf: 12,
                alpha: true,
            }),
    )
    .await;
    let mut square = vec![];
    ImageProcessor
        .execute(RenderImage::blank(Canvas::exact(64, 64), &mut square))
        .await
        .unwrap();
    for (name, clip, layer) in [
        ("clip", Clip::video(&webm), None),
        ("layer", Clip::image(&square, 4), Some(Layer::video(&webm))),
        (
            "mask",
            Clip::image(&square, 4),
            Some(Layer::color([255; 4]).with_mask(Mask::Video {
                path: &webm,
                offset_frames: 0,
                channel: MaskChannel::Alpha,
            })),
        ),
    ] {
        let out = d.path().join(name);
        let mut req = RenderVideo::new([clip], &out)
            .with_audio(VideoAudio::Silent)
            .with_fps(10)
            .with_encoding(VideoEncoding::PngSequence);
        if let Some(l) = layer {
            req = req.with_layer(l)
        } else {
            req = req.with_canvas(Canvas::exact(96, 64))
        }
        run(&p, req).await;
        let im = image::open(out.join("000000.png")).unwrap().into_rgba8();
        let x = im.width() / 2;
        assert!(im[(x, 32)][3] > 240, "{name} center");
        for at in [(x, 3), (x, 19), (3, 32)] {
            assert!(im[at][3] < 10, "{name} at {at:?} {:?}", im[at]);
        }
    }
    let wav = d.path().join("again.wav");
    let soundtrack = AudioMix::new([AudioClip::new(&webm)]);
    p.execute(RenderAudio::new(&soundtrack, &wav))
        .await
        .unwrap();
    assert!(
        p.execute(CountAudioSamples::new(&wav, 48000))
            .await
            .unwrap()
            >= 12000
    );
}

#[tokio::test]
#[ignore = "uses FFmpeg"]
async fn embedded_loop_impulses_follow_fractional_frame_clock() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("pulse.mov");
    tool(&[
        "-f",
        "lavfi",
        "-i",
        "color=s=32x32:r=59:d=0.2",
        "-f",
        "lavfi",
        "-i",
        r"aevalsrc=if(eq(n\,80)\,1\,0):s=48000:d=0.2",
        "-c:v",
        "libx264",
        "-c:a",
        "pcm_s16le",
        src.to_str().unwrap(),
    ]);
    let p = MediaProcessorOptions::default().create().await.unwrap();
    let frames = 600;
    for (name, mode, trim, cycle) in [
        ("repeat", Playback::Repeat { frames }, 0..1, 1),
        ("ping", Playback::PingPong { frames }, 0..3, 4),
        (
            "seamless",
            Playback::Seamless {
                frames,
                overlap_frames: 1,
            },
            0..2,
            1,
        ),
    ] {
        let dst = d.path().join(format!("{name}.mov"));
        run(
            &p,
            RenderVideo::new(
                [Clip::video(&src).with_trim(trim).with_playback(mode)],
                &dst,
            )
            .with_fps(59)
            .with_encoding(VideoEncoding::ProRes { alpha: false }),
        )
        .await;
        let data = tool(&[
            "-i",
            dst.to_str().unwrap(),
            "-map",
            "0:a:0",
            "-ac",
            "1",
            "-f",
            "s16le",
            "-",
        ]);
        let position = |frame: usize| (frame * 48000 + 29) / 59;
        assert_eq!(data.len() / 2, position(frames as usize));
        for frame in [0, 300, 600 - cycle] {
            let center = position(frame) + 80;
            let peak = (center - 60..=center + 60)
                .map(|i| {
                    (
                        i16::from_le_bytes([data[2 * i], data[2 * i + 1]]).unsigned_abs(),
                        i,
                    )
                })
                .max()
                .unwrap();
            assert!(
                peak.0 > 500 && peak.1.abs_diff(center) <= 1,
                "{name} frame {frame}, peak {peak:?}, expected {center}"
            );
        }
    }
}

#[tokio::test]
#[ignore = "uses FFmpeg"]
async fn capped_fades_use_the_shorter_of_decoded_samples_and_limit() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("short.wav");
    tool(&[
        "-f",
        "lavfi",
        "-i",
        "sine=r=44100:d=0.1",
        src.to_str().unwrap(),
    ]);
    let p = MediaProcessorOptions::default().create().await.unwrap();
    for (cap, expected) in [(811, 811), (5000, 4800)] {
        let dst = d.path().join(format!("{cap}.wav"));
        let mix = AudioMix::new([AudioClip::new(&src)
            .with_max_duration(AudioTime::Samples(cap))
            .with_fade_out(AudioTime::Samples(350))]);
        p.execute(RenderAudio::new(&mix, &dst)).await.unwrap();
        assert_eq!(
            p.execute(CountAudioSamples::new(&dst, 48000))
                .await
                .unwrap(),
            expected
        );
    }
}

#[tokio::test]
#[ignore = "uses FFmpeg"]
async fn invisible_layers_reject_invalid_requests_before_publication() {
    let dir = tempfile::tempdir().unwrap();
    let src = fixture(dir.path());
    let p = MediaProcessorOptions::default().create().await.unwrap();
    let out = dir.path().join("must-not-exist.mp4");
    let single = [Cue::new(0..1, "ABC")];
    let bad = [Cue::new(0..4, "AB"), Cue::new(3..6, "CD")];
    let keys = [(2, (1, 1)), (2, (2, 2))];
    for layer in [
        Layer::color([0; 4]).with_motion(Motion::new().with_scale(1., f64::NAN)),
        Layer::color([0; 4]).with_motion(Motion::new().with_offset_keys(&keys)),
        Layer::color([0; 4])
            .with_motion(Motion::new())
            .with_blend(Blend::Screen),
        Layer::subtitles(TextBox::tight(), &[]).with_opacity(0.),
        Layer::subtitles(TextBox::tight(), &bad).with_opacity(0.),
        Layer::subtitles(TextBox::tight().with_font_size(0), &single).with_opacity(0.),
        Layer::color([0; 4]).with_mask(Mask::Video {
            path: &src,
            channel: MaskChannel::Luminance,
            offset_frames: 1,
        }),
    ] {
        let err = p
            .execute(
                RenderVideo::new([&src], &out)
                    .with_fps(12)
                    .with_layer(layer),
            )
            .await
            .unwrap_err();
        let diagnostic = err.local_media().unwrap();
        assert_eq!(diagnostic.input_index, Some(1), "{err:?}");
        assert_eq!(diagnostic.issue, LocalIssue::InvalidRequest, "{err:?}");
        assert!(!out.exists());
    }
}

#[tokio::test]
#[ignore = "uses FFmpeg"]
async fn subtitle_motion_and_clipping_match_text_layers() {
    let dir = tempfile::tempdir().unwrap();
    let mut blank = vec![];
    ImageProcessor
        .execute(RenderImage::blank(Canvas::exact(192, 96), &mut blank))
        .await
        .unwrap();
    let p = MediaProcessorOptions::default().create().await.unwrap();
    let style = TextBox::tight().with_font_size(20);
    let cues = [Cue::new(0..4, "Hello")];
    fn animate(layer: Layer<'_>) -> Layer<'_> {
        layer.at(Anchor::CenterLeft).offset(-70, 0).with_motion(
            Motion::new()
                .with_offset((0, 0), (125, 0))
                .with_rotation(0., 30.),
        )
    }
    let render = async |name: &str, layers: Vec<Layer<'_>>| {
        let out = dir.path().join(name);
        let mut request = RenderVideo::new([Clip::image(&blank, 4)], &out)
            .with_encoding(VideoEncoding::PngSequence);
        for layer in layers {
            request = request.with_layer(layer);
        }
        run(&p, request).await;
        (0..4)
            .map(|i| {
                image::open(out.join(format!("{i:06}.png")))
                    .unwrap()
                    .into_rgba8()
            })
            .collect::<Vec<_>>()
    };
    let text = render("text", vec![animate(Layer::text(style, "Hello"))]).await;
    let track = render("track", vec![animate(Layer::subtitles(style, &cues))]).await;
    assert!(text[0].pixels().all(|p| p[3] == 0));
    assert!(text[3].pixels().any(|p| p[3] > 100));
    for i in 0..4 {
        assert!(text[i] == track[i], "frame {i}");
    }
    let cues = [Cue::new(0..1, "A"), Cue::new(2..4, "longer line")];
    let track = render(
        "different",
        vec![
            Layer::subtitles(style, &cues)
                .at(Anchor::BottomCenter)
                .offset(0, 3),
        ],
    )
    .await;
    let text = render(
        "individual",
        cues.iter()
            .map(|c| {
                Layer::text(style, c.text)
                    .at(Anchor::BottomCenter)
                    .offset(0, 3)
                    .during(c.frames.clone())
            })
            .collect(),
    )
    .await;
    for i in 0..4 {
        assert!(text[i] == track[i], "frame {i}");
    }
}
