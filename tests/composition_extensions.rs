#![cfg(feature = "ffmpeg")]
use mediacogs::{
    audio::*, error::*, geometry::*, image::*, inspect::*, layer::*, subtitle::*, text::*,
    video::*, *,
};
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
        panic!("{e:?} {:?}", e.diagnostic().and_then(|d| d.stderr()))
    }
}
#[tokio::test]
#[ignore = "uses FFmpeg"]
async fn numbered_playback() {
    let d = tempfile::tempdir().unwrap();
    let src = fixture(d.path());
    let orig = pixels(&src);
    let p = mediacogs::MediaProcessor::system().await.unwrap();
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
            mediacogs::Video::from_iter([mediacogs::video::Clip::Video(
                mediacogs::video::VideoClip::new(&src)
                    .trim(2..6)
                    .playback(mode),
            )])
            .fps(12)
            .mp4(&out),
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
            .execute(AudioDuration::new(&out).basis(DurationBasis::StreamOrContainer))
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
    let p = mediacogs::MediaProcessor::system().await.unwrap();
    let ms = Duration::from_millis;
    let a = AudioClip::new(&src)
        .trim(ms(100)..ms(500))
        .fade_in(ms(20))
        .effect(AudioEffect::HighPass { hz: 50 });
    let b = AudioClip::new(&src)
        .trim(ms(0)..ms(200))
        .loop_for(ms(500))
        .fade_out(ms(50));
    let mix = AudioMix::new()
        .append(a)
        .join(AudioTransition::crossfade(ms(100)), b)
        .place(ms(600), AudioClip::new(&src).limit(ms(200)))
        .effect(AudioEffect::Limiter { peak_db: -1. });
    let wav = d.path().join("out.wav");
    p.execute((mix).wav(&wav)).await.unwrap();
    assert_eq!(
        p.execute(CountAudioSamples::new(&wav, 48000))
            .await
            .unwrap(),
        38400
    );
    run(
        &p,
        mediacogs::Video::from_iter([&src])
            .clip_audio(ClipAudio::Muted)
            .soundtrack(&mix)
            .mp4(&d.path().join("mixed.mp4")),
    )
    .await;
}

#[tokio::test]
#[ignore = "uses FFmpeg"]
async fn animate_and_mask() {
    let d = tempfile::tempdir().unwrap();
    let src = fixture(d.path());
    let m = mediacogs::MediaProcessor::system().await.unwrap();
    let moving = Layer::color([255, 0, 0, 255])
        .sizing(mediacogs::layer::Sizing::Fit(Fit::contain(16, 16)))
        .during(1..10)
        .motion(
            Motion::new()
                .offset_keys(&[(0, (0, 0)), (4, (20, 20)), (8, (40, 40))])
                .scale(1., 1.2)
                .rotation_degrees(0., 60.)
                .opacity(1., 0.8),
        );
    let out = d.path().join("out.mp4");
    run(
        &m,
        mediacogs::Video::from_iter([mediacogs::video::Clip::Video(
            mediacogs::video::VideoClip::new(&src)
                .pan_zoom(Rect::new(0, 0, 64, 64), Rect::new(8, 8, 48, 48)),
        )])
        .fps(12)
        .layer(moving)
        .mp4(&out),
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
        mediacogs::Video::from_iter([&src])
            .fps(12)
            .layer(Layer::color([255; 4]).mask(Mask::Video {
                path: &src,
                channel: MaskChannel::Luminance,
                offset_frames: 0,
            }))
            .mp4(&masked),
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
    let m = mediacogs::MediaProcessor::system().await.unwrap();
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
            mediacogs::Video::new()
                .append(&src)
                .join(t, &src)
                .fps(12)
                .effect_in(Rect::new(0, 0, 32, 32), Effect::Brightness { delta: 0.5 })
                .mp4(&out),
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
    let m = mediacogs::MediaProcessor::system().await.unwrap();
    let parts = d.path().join("frames");
    let extract = || ExtractFrames::new(&src, &[0, 5, 11], &parts).fps(12);
    m.execute(extract()).await.unwrap();
    let first = parts.join("000000.png");
    let last = parts.join("000002.png");
    assert!(
        m.execute(CompareFrames::new(&first, &last))
            .await
            .unwrap()
            .red
            > 210.
    );
    assert_eq!(
        m.execute(extract())
            .await
            .unwrap_err()
            .diagnostic()
            .unwrap()
            .issue,
        Issue::TargetExists
    );
    let failed = d.path().join("bad");
    assert!(
        m.execute(ExtractFrames::new(&src, &[0, 1000], &failed))
            .await
            .is_err()
    );
    assert!(!failed.exists());
    let mut png = vec![];
    m.execute(ContactSheet::new(&src, &mut png).canvas(Canvas::new(160, 90)))
        .await
        .unwrap();
    assert_eq!(::image::load_from_memory(&png).unwrap().width(), 160);
    let out = d.path().join("burned.mp4");
    let cues = [Cue::new(1..4, "Hi"), Cue::new(6..10, "दिल्ली")];
    run(
        &m,
        mediacogs::Video::from_iter([&src])
            .fps(12)
            .layer(Layer::subtitles(&cues, TextBox::tight().font_size(18)).anchor(Anchor::Center))
            .mp4(&out),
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
    let p = mediacogs::MediaProcessor::system().await.unwrap();
    let mut png = vec![];
    ImageProcessor
        .execute(
            mediacogs::Image::blank(Canvas::new(64, 64))
                .png()
                .to_buffer(&mut png),
        )
        .await
        .unwrap();
    let timed = [TimedCue {
        time: Duration::ZERO..Duration::from_millis(200),
        text: "Hello Delhi".into(),
    }];
    let m = d.path().join("sub.mp4");
    run(
        &p,
        mediacogs::Video::from_iter([&src])
            .subtitle_track(mediacogs::subtitle::SubtitleTrack::new("eng", &timed))
            .mp4(&m),
    )
    .await;
    assert_eq!(
        p.execute(ProbeMedia::new(&m)).await.unwrap().streams.len(),
        3
    );
    for (i, profile) in [
        None,
        Some(VideoEncoding::ProRes { alpha: true }),
        Some(VideoEncoding::Vp9 {
            crf: 18,
            alpha: true,
        }),
        Some(VideoEncoding::Gif),
        Some(VideoEncoding::H265 {
            crf: 20,
            preset: Preset::Fast,
        }),
    ]
    .into_iter()
    .enumerate()
    {
        let out = d.path().join(format!("export{i}"));
        let layer = Layer::color([255, 0, 0, 255])
            .sizing(mediacogs::layer::Sizing::Fit(Fit::contain(16, 16)));
        let movie = mediacogs::Video::new()
            .append(mediacogs::video::Still::new(&png, 5))
            .fps(10)
            .layer(layer);
        let request = match profile {
            Some(encoding) => movie.file(&out, encoding),
            None => movie.png_sequence(&out),
        };
        run(&p, request.silent()).await;
        if i == 0 {
            assert_eq!(out.read_dir().unwrap().count(), 5);
            let image = ::image::open(out.join("000000.png")).unwrap().into_rgba8();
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
    let mix =
        AudioMix::default().place(Duration::from_millis(50), AudioClip::new(src).gain_db(-8.));
    let mock = MediaMock::builder()
        .media(
            Media::render_audio(Fixture::bytes(b"sound")).matching("shared gain", |r| {
                r.mix().placements()[0].1.get_gain_db() == -8.
            }),
        )
        .media(
            Media::render_video(Fixture::bytes(b"movie")).matching("same offset", |r| {
                r.video().get_soundtrack().unwrap().placements()[0].0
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
    mock.execute((mix).wav(&root.path().join("score")))
        .await
        .unwrap();
    mock.execute(
        mediacogs::Video::from_iter([src])
            .soundtrack(&mix)
            .mp4(&root.path().join("out")),
    )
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
    let p = mediacogs::MediaProcessor::system().await.unwrap();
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
        .trim(ms(0)..ms(1000))
        .effect(AudioEffect::Tempo { factor: 1.25 })
        .effect(AudioEffect::Pitch { semitones: 3. })
        .effect(AudioEffect::Echo {
            delay: ms(15),
            decay: 0.2,
        })
        .effect(AudioEffect::LowPass { hz: 4000 })
        .effect(AudioEffect::Equalizer {
            hz: 900,
            q: 1.0,
            gain_db: 1.,
        })
        .effect(AudioEffect::Compressor {
            threshold_db: -15.,
            ratio: 2.,
            attack: ms(5),
            release: ms(30),
        })
        .effect(AudioEffect::Reverb {
            impulse: &ir,
            wet: 0.5,
        });
    let norm = AudioEffect::Normalize {
        lufs: -18.,
        true_peak_db: -1.,
    };
    let mix = AudioMix::from_iter([source]).effect(norm);
    let wav = d.path().join("eq.wav");
    p.execute((mix).wav(&wav)).await.unwrap();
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
    p.execute((mix).mp3(&mp3, 192)).await.unwrap();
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
    let bad = AudioMix::from_iter([AudioClip::new(&silence).effect(norm)]);
    let out = d.path().join("unmeasured.mp4");
    let err = p
        .execute(
            mediacogs::Video::from_iter([&src])
                .soundtrack(&bad)
                .mp4(&out),
        )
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
    let p = mediacogs::MediaProcessor::system().await.unwrap();
    let out = d.path().join("anim.webp");
    let result = p
        .execute(
            mediacogs::Video::from_iter([&src])
                .fps(10)
                .clip_audio(ClipAudio::Muted)
                .file(&out, VideoEncoding::AnimatedWebP),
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
            err.diagnostic().unwrap().issue,
            Issue::IncompatibleBuild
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
    let p = mediacogs::MediaProcessor::system().await.unwrap();
    let dst = dir.path().join("movie.mp4");
    let mark = [Highlight {
        frames: 1..3,
        bytes: 0.."दिल्ली".len(),
        color: [255, 0, 0],
    }];
    let track = [Cue::new(0..4, "दिल्ली").highlights(&mark)];
    let title = Layer::subtitles(&track, TextBox::tight().font_size(20))
        .anchor(Anchor::Center)
        .during(3..7);
    run(
        &p,
        mediacogs::Video::from_iter([&src])
            .fps(12)
            .layer(title)
            .layer(
                Layer::color([255; 4])
                    .sizing(mediacogs::layer::Sizing::Fit(Fit::contain(16, 8)))
                    .mask(Mask::Video {
                        path: &src,
                        channel: MaskChannel::Luminance,
                        offset_frames: 0,
                    })
                    .rotate_degrees(90.)
                    .during(8..12),
            )
            .mp4(&dst),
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
    let bad = [Cue::new(0..4, "दिल्ली").highlights(&marks)];
    let error = p
        .execute(
            mediacogs::Video::from_iter([&src])
                .layer(Layer::subtitles(&bad, TextBox::tight()))
                .mp4(&failed),
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("cue 0"), "{error:?}");
    assert!(!failed.exists());
    let bad_layer = Layer::video(&src, 0).mask(Mask::Video {
        path: &src,
        channel: MaskChannel::Luminance,
        offset_frames: 1,
    });
    let error = p
        .execute(
            mediacogs::Video::from_iter([&src])
                .layer(bad_layer)
                .mp4(&failed),
        )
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
    let p = mediacogs::MediaProcessor::system().await.unwrap();
    let wav = dir.path().join("seamless.wav");
    let s = AudioTime::Samples;
    let track = AudioClip::new(&src)
        .trim(s(100)..s(4900))
        .seamless_loop(s(25123), s(1200));
    let mix = AudioMix::default().place(s(490), track);
    p.execute((mix).wav(&wav)).await.unwrap();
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
    let bad = AudioMix::from_iter([AudioClip::new(&src)
        .trim(s(0)..s(60))
        .seamless_loop(s(80), s(31))]);
    assert!(p.execute((bad).wav(&failed)).await.is_err());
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
    let movie = mediacogs::Video::new().append(mediacogs::video::Still::new(b"unused", 1));
    let request = || movie.png_sequence(&target);
    let (a, b) = (script(), script());
    let (x, y) = tokio::join!(a.execute(request()), b.execute(request()));
    let (winner, loser, err) = match (x, y) {
        (Ok(()), Err(e)) => (a, b, e),
        (Err(e), Ok(())) => (b, a, e),
        pair => panic!("expected one exclusive winner, got {pair:?}"),
    };
    winner.verify().unwrap();
    assert!(loser.verify().is_err());
    assert_eq!(err.diagnostic().unwrap().issue, Issue::TargetExists);
    assert_eq!(std::fs::read(target.join("000000.png")).unwrap(), b"one");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[tokio::test]
#[ignore = "uses FFmpeg"]
async fn transparent_contain_and_webm_round_trip() {
    let d = tempfile::tempdir().unwrap();
    let p = mediacogs::MediaProcessor::system().await.unwrap();
    let mut blank = vec![];
    ImageProcessor
        .execute(
            mediacogs::Image::blank(Canvas::new(64, 32))
                .png()
                .to_buffer(&mut blank),
        )
        .await
        .unwrap();
    let tone = fixture(d.path());
    let mix = AudioMix::from_iter([
        AudioClip::new(&tone).trim(AudioTime::Samples(0)..AudioTime::Samples(12000))
    ]);
    let webm = d.path().join("card.webm");
    run(
        &p,
        mediacogs::Video::from_iter([mediacogs::video::Clip::Still(mediacogs::video::Still::new(
            &blank, 5,
        ))])
        .fps(10)
        .canvas(Canvas::new(64, 64))
        .layer(
            Layer::color([255, 0, 0, 255])
                .sizing(mediacogs::layer::Sizing::Fit(Fit::contain(16, 16)))
                .anchor(Anchor::Center),
        )
        .soundtrack(&mix)
        .file(
            &webm,
            VideoEncoding::Vp9 {
                crf: 12,
                alpha: true,
            },
        ),
    )
    .await;
    let mut square = vec![];
    ImageProcessor
        .execute(
            mediacogs::Image::blank(Canvas::new(64, 64))
                .png()
                .to_buffer(&mut square),
        )
        .await
        .unwrap();
    for (name, clip, layer) in [
        (
            "clip",
            mediacogs::video::Clip::Video(mediacogs::video::VideoClip::new(&webm)),
            None,
        ),
        (
            "layer",
            mediacogs::video::Clip::Still(mediacogs::video::Still::new(&square, 4)),
            Some(Layer::video(&webm, 0)),
        ),
        (
            "mask",
            mediacogs::video::Clip::Still(mediacogs::video::Still::new(&square, 4)),
            Some(Layer::color([255; 4]).mask(Mask::Video {
                path: &webm,
                offset_frames: 0,
                channel: MaskChannel::Alpha,
            })),
        ),
    ] {
        let out = d.path().join(name);
        let mut req = mediacogs::Video::new().append(clip).fps(10);
        if let Some(l) = layer {
            req = req.layer(l);
        } else {
            req = req.canvas(Canvas::new(96, 64));
        }
        run(&p, req.png_sequence(&out).silent()).await;
        let im = ::image::open(out.join("000000.png")).unwrap().into_rgba8();
        let x = im.width() / 2;
        assert!(im[(x, 32)][3] > 240, "{name} center");
        for at in [(x, 3), (x, 19), (3, 32)] {
            assert!(im[at][3] < 10, "{name} at {at:?} {:?}", im[at]);
        }
    }
    let wav = d.path().join("again.wav");
    let soundtrack = AudioMix::from_iter([AudioClip::new(&webm)]);
    p.execute((soundtrack).wav(&wav)).await.unwrap();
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
    let p = mediacogs::MediaProcessor::system().await.unwrap();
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
            mediacogs::Video::from_iter([mediacogs::video::Clip::Video(
                mediacogs::video::VideoClip::new(&src)
                    .trim(trim)
                    .playback(mode),
            )])
            .fps(59)
            .file(&dst, VideoEncoding::ProRes { alpha: false }),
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
    let p = mediacogs::MediaProcessor::system().await.unwrap();
    for (cap, expected) in [(811, 811), (5000, 4800)] {
        let dst = d.path().join(format!("{cap}.wav"));
        let mix = AudioMix::from_iter([AudioClip::new(&src)
            .limit(AudioTime::Samples(cap))
            .fade_out(AudioTime::Samples(350))]);
        p.execute((mix).wav(&dst)).await.unwrap();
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
    let p = mediacogs::MediaProcessor::system().await.unwrap();
    let out = dir.path().join("must-not-exist.mp4");
    let single = [Cue::new(0..1, "ABC")];
    let bad = [Cue::new(0..4, "AB"), Cue::new(3..6, "CD")];
    let keys = [(2, (1, 1)), (2, (2, 2))];
    for layer in [
        Layer::color([0; 4]).motion(Motion::new().scale(1., f64::NAN)),
        Layer::color([0; 4]).motion(Motion::new().offset_keys(&keys)),
        Layer::color([0; 4])
            .motion(Motion::new())
            .blend(Blend::Screen),
        Layer::subtitles(&[], TextBox::tight()).opacity(0.),
        Layer::subtitles(&bad, TextBox::tight()).opacity(0.),
        Layer::subtitles(&single, TextBox::tight().font_size(0)).opacity(0.),
        Layer::color([0; 4]).mask(Mask::Video {
            path: &src,
            channel: MaskChannel::Luminance,
            offset_frames: 1,
        }),
    ] {
        let err = p
            .execute(
                mediacogs::Video::from_iter([&src])
                    .fps(12)
                    .layer(layer)
                    .mp4(&out),
            )
            .await
            .unwrap_err();
        let diagnostic = err.diagnostic().unwrap();
        assert_eq!(diagnostic.input_index, Some(1), "{err:?}");
        assert_eq!(diagnostic.issue, Issue::InvalidRequest, "{err:?}");
        assert!(!out.exists());
    }
}

#[tokio::test]
#[ignore = "uses FFmpeg"]
async fn subtitle_motion_and_clipping_match_text_layers() {
    let dir = tempfile::tempdir().unwrap();
    let mut blank = vec![];
    ImageProcessor
        .execute(
            mediacogs::Image::blank(Canvas::new(192, 96))
                .png()
                .to_buffer(&mut blank),
        )
        .await
        .unwrap();
    let p = mediacogs::MediaProcessor::system().await.unwrap();
    let style = TextBox::tight().font_size(20);
    let cues = [Cue::new(0..4, "Hello")];
    fn animate(layer: Layer<'_>) -> Layer<'_> {
        layer.anchor(Anchor::CenterLeft).offset(-70, 0).motion(
            Motion::new()
                .offset((0, 0), (125, 0))
                .rotation_degrees(0., 30.),
        )
    }
    let render = async |name: &str, layers: Vec<Layer<'_>>| {
        let out = dir.path().join(name);
        let mut plan = mediacogs::Video::new().append(mediacogs::video::Still::new(&blank, 4));
        for layer in layers {
            plan = plan.layer(layer);
        }
        run(&p, plan.png_sequence(&out)).await;
        (0..4)
            .map(|i| {
                ::image::open(out.join(format!("{i:06}.png")))
                    .unwrap()
                    .into_rgba8()
            })
            .collect::<Vec<_>>()
    };
    let text = render("text", vec![animate(Layer::text("Hello", style))]).await;
    let track = render("track", vec![animate(Layer::subtitles(&cues, style))]).await;
    assert!(text[0].pixels().all(|p| p[3] == 0));
    assert!(text[3].pixels().any(|p| p[3] > 100));
    for i in 0..4 {
        assert!(text[i] == track[i], "frame {i}");
    }
    let cues = [Cue::new(0..1, "A"), Cue::new(2..4, "longer line")];
    let track = render(
        "different",
        vec![
            Layer::subtitles(&cues, style)
                .anchor(Anchor::BottomCenter)
                .offset(0, 3),
        ],
    )
    .await;
    let text = render(
        "individual",
        cues.iter()
            .map(|c| {
                Layer::text(c.text, style)
                    .anchor(Anchor::BottomCenter)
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

#[tokio::test]
#[ignore = "uses FFmpeg"]
async fn review_regression_rejects_invalid_jpeg_before_publication() {
    let dir = tempfile::tempdir().unwrap();
    let src = fixture(dir.path());
    let media = mediacogs::MediaProcessor::system().await.unwrap();
    let mut buffer = vec![42];
    for quality in [0, 101] {
        let err = media
            .execute(ContactSheet::new(&src, &mut buffer).encoding(ImageEncoding::Jpeg { quality }))
            .await
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Validation);
        assert_eq!(buffer, [42]);
    }
}

#[tokio::test]
#[ignore = "uses FFmpeg"]
async fn review_regression_validates_shaped_invisible_cues() {
    let dir = tempfile::tempdir().unwrap();
    let src = fixture(dir.path());
    let media = mediacogs::MediaProcessor::system().await.unwrap();
    let marks = [Highlight {
        frames: 0..1,
        bytes: 0.."क".len(),
        color: [255, 0, 0],
    }];
    let cues = [Cue::new(0..2, "कि").highlights(&marks)];
    for (name, opacity, fade) in [("visible", 1., 0), ("hidden", 0., 0), ("faded", 1., 2)] {
        let mut layer = Layer::subtitles(&cues, TextBox::tight()).opacity(opacity);
        if fade > 0 {
            layer = layer.during(0..2).fade_in(fade).fade_out(fade);
        }
        let out = dir.path().join(name);
        let err = media
            .execute(mediacogs::Video::from_iter([&src]).layer(layer).mp4(&out))
            .await
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Validation);
        assert!(err.to_string().contains("cue 0"), "{err:?}");
        assert_eq!(err.diagnostic().unwrap().input_index, Some(1));
        assert!(!out.exists());
    }
}

#[tokio::test]
#[ignore = "uses FFmpeg"]
async fn review_regression_validates_options_before_opening_media() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing");
    let out = dir.path().join("out");
    let media = mediacogs::MediaProcessor::system().await.unwrap();
    let err = media
        .execute(MeasureMotion::new(&missing, 24, 0))
        .await
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Validation);
    let err = media
        .execute(
            mediacogs::Video::new()
                .join(Transition::dissolve(3), &missing)
                .mp4(&out),
        )
        .await
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Validation);
    assert!(!out.exists());
}

#[tokio::test]
#[ignore = "uses FFmpeg"]
async fn review_regression_opening_crop_sets_canvas() {
    let dir = tempfile::tempdir().unwrap();
    let src = fixture(dir.path());
    let media = mediacogs::MediaProcessor::system().await.unwrap();
    let image = dir.path().join("still.png");
    media
        .execute(ExtractLastFrame::new(&src, &image))
        .await
        .unwrap();
    let crop = Rect::new(0, 0, 32, 32);
    for (name, clip) in [
        (
            "still",
            mediacogs::video::Clip::Still(
                mediacogs::video::Still::new(&image, 2).pan_zoom(crop, crop),
            ),
        ),
        (
            "movie",
            mediacogs::video::Clip::Video(
                mediacogs::video::VideoClip::new(&src).pan_zoom(crop, crop),
            ),
        ),
    ] {
        let out = dir.path().join(name);
        media
            .execute(mediacogs::Video::from_iter([clip]).mp4(&out))
            .await
            .unwrap();
        let info = media.execute(ProbeMedia::new(&out)).await.unwrap();
        assert_eq!(info.picture().unwrap().canvas, Some(Canvas::new(32, 32)));
    }
}

#[tokio::test]
#[ignore = "uses FFmpeg"]
async fn one_video_plan_has_independent_deliveries_and_silence() {
    let dir = tempfile::tempdir().unwrap();
    let source = fixture(dir.path());
    let missing = dir.path().join("unused.wav");
    let media = MediaProcessor::system().await.unwrap();
    let waveform = dir.path().join("sound.wav");
    let mix = AudioMix::new().append(AudioClip::new(&source).limit(Duration::from_millis(300)));
    media.execute(mix.wav(&waveform)).await.unwrap();
    let movie = Video::new()
        .append(VideoClip::new(&source))
        .fps(20)
        .limit(Duration::from_millis(475))
        .clip_audio(ClipAudio::Replace(&waveform))
        .soundtrack(&mix);
    let voiced = dir.path().join("voiced.mp4");
    let silent = dir.path().join("silent.webm");
    let frames = dir.path().join("frames");
    media.execute(movie.mp4(&voiced)).await.unwrap();
    media.execute(movie.webm(&silent).silent()).await.unwrap();
    media
        .execute(movie.png_sequence(&frames).silent())
        .await
        .unwrap();
    let sound = media.execute(ProbeMedia::new(&voiced)).await.unwrap();
    let picture = media.execute(ProbeMedia::new(&silent)).await.unwrap();
    assert!(sound.audio().is_some());
    assert!(picture.audio().is_none());
    assert_eq!(sound.picture().unwrap().frame_count, Some(9));
    assert_eq!(
        media
            .execute(MeasurePictureTiming::new(&silent))
            .await
            .unwrap()
            .duration,
        Duration::from_millis(450)
    );
    assert_eq!(frames.read_dir().unwrap().count(), 9);

    let replacement = movie.clip_audio(ClipAudio::Replace(&missing));
    let dest = dir.path().join("no-replacement.mp4");
    media
        .execute(replacement.mp4(&dest).silent())
        .await
        .unwrap();
    assert!(
        media
            .execute(ProbeMedia::new(&dest))
            .await
            .unwrap()
            .audio()
            .is_none()
    );
}
