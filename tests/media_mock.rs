#![cfg(all(feature = "testing", feature = "ffmpeg"))]
use mediacogs::{
    testing::{Fixture, Media, MediaMock},
    *,
};
use std::time::Duration;
#[tokio::test]
async fn local_artifact_file_and_buffer_fixtures() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("fixture.mp4");
    let output = temp.path().join("final.mp4");
    tokio::fs::write(&input, b"prerecorded content")
        .await
        .unwrap();
    let mock = MediaMock::builder()
        .media(
            Media::render_video(Fixture::file(&input))
                .matching("one clip", |req| req.clips().len() == 1),
        )
        .audio_duration(Duration::from_secs(8))
        .render_image(Fixture::bytes(b"png fixture".to_vec()))
        .build()
        .unwrap();
    let local = &mock;
    local
        .execute(
            RenderVideo::new([input.as_path()], &output)
                .with_timing(mediacogs::ClipTiming::Duration),
        )
        .await
        .unwrap();
    assert_eq!(
        tokio::fs::read(&output).await.unwrap(),
        b"prerecorded content"
    );
    assert_eq!(
        local.execute(AudioDuration::new(&output)).await.unwrap(),
        Duration::from_secs(8)
    );
    let mut buffer = vec![0];
    local
        .execute(RenderImage::new(ImageInput::File(&input), &mut buffer))
        .await
        .unwrap();
    assert_eq!(buffer, b"png fixture");
    mock.verify().unwrap();
}

#[tokio::test]
async fn fixture_io_failure_retains_destination_and_fails_verification() {
    let temp = tempfile::tempdir().unwrap();
    let output = temp.path().join("existing.mp4");
    tokio::fs::write(&output, b"old").await.unwrap();
    let mock = MediaMock::builder()
        .render_video(Fixture::bytes(b"new".to_vec()))
        .build()
        .unwrap();
    assert!(
        mock.execute(
            RenderVideo::new([output.as_path()], &output)
                .with_timing(mediacogs::ClipTiming::Duration)
        )
        .await
        .is_err()
    );
    assert_eq!(tokio::fs::read(&output).await.unwrap(), b"old");
    assert!(mock.verify().is_err());
    let mock = MediaMock::builder()
        .render_image(Fixture::file(temp.path().join("missing.png")))
        .build()
        .unwrap();
    let mut buffer = vec![42];
    assert!(
        mock.execute(RenderImage::new(ImageInput::File(&output), &mut buffer,))
            .await
            .is_err()
    );
    assert_eq!(buffer, vec![42]);
    assert!(mock.verify().is_err());
}
#[tokio::test]
async fn scripted_measure_and_mixed_timeline_preserve_the_callers_inputs() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out.mp4");
    let path = dir.path().join("unopened.mp4");
    let style = TextBox::tight().with_weight(700);
    let expected = Canvas::exact(40, 20);
    let mock = MediaMock::builder()
        .media(
            Media::measure_text(expected).matching("title layout", move |r| {
                r.text() == "Hello" && r.layout() == &style
            }),
        )
        .media(Media::render_image(Fixture::bytes(b"card")).matching(
            "measured canvas and paint order",
            move |r| {
                r.input().is_none()
                    && r.blank_canvas() == Some(expected)
                    && r.layers() == [Layer::color([0, 0, 0, 255]), Layer::text(style, "Hello")]
            },
        ))
        .media(
            Media::render_video(Fixture::bytes(b"movie")).matching("timed title", {
                let path = path.clone();
                move |r| {
                    r.clips() == [Clip::image(&b"card"[..], 1), Clip::video(&path)]
                        && r.canvas == Some(expected)
                        && r.fps == 30
                        && r.layers() == [Layer::text(style, "Hello").during(1..30)]
                }
            }),
        )
        .build()
        .unwrap();
    let local = &mock;
    let canvas = local
        .execute(MeasureText::new(style, "Hello"))
        .await
        .unwrap();
    let mut card = Vec::new();
    local
        .execute(
            RenderImage::blank(canvas, &mut card)
                .with_layer(Layer::color([0, 0, 0, 255]))
                .with_layer(Layer::text(style, "Hello")),
        )
        .await
        .unwrap();
    local
        .execute(
            RenderVideo::new([Clip::image(&card[..], 1), Clip::video(&path)], &out)
                .with_canvas(canvas)
                .with_fps(30)
                .with_layer(Layer::text(style, "Hello").during(1..30)),
        )
        .await
        .unwrap();
    assert_eq!(std::fs::read(out).unwrap(), b"movie");
    mock.verify().unwrap();
}

#[tokio::test]
async fn probes_and_edits_use_borrowed_requests_without_opening_sources() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("missing.mp4");
    let timing = PictureTiming {
        duration: Duration::from_secs(1),
        average_frame_interval: Duration::from_millis(40),
    };
    let mock = MediaMock::builder()
        .probe_media(MediaInfo::new(None, vec![]))
        .media(
            Media::validate_media(())
                .matching("primary picture", |r| r.expected == MediaProfile::Video),
        )
        .media(
            Media::count_audio_samples(48000).matching("sample clock", |r| r.at_rate_hz == 48000),
        )
        .measure_picture_timing(timing)
        .detect_audible_span(AudibleSpan::NoSustainedAudio)
        .media(
            Media::video_thumbnail(Fixture::bytes(b"preview"))
                .matching("time", |r| r.timestamp == Duration::from_millis(80)),
        )
        .extract_last_frame(Fixture::bytes(b"end"))
        .media(
            Media::render_audio(Fixture::bytes(b"mix"))
                .matching("gain", |r| r.mix.clips()[0].gain_db == -6.0),
        )
        .trim_video(Fixture::bytes(b"short"))
        .media(
            Media::trim_video_frames(Fixture::bytes(b"one")).matching("frames", |r| r.frames == 1),
        )
        .copy_video_stream(Fixture::bytes(b"silent"))
        .build()
        .unwrap();
    assert!(
        mock.execute(ProbeMedia::new(&input))
            .await
            .unwrap()
            .audio()
            .is_none()
    );
    mock.execute(ValidateMedia::new(&input, MediaProfile::Video))
        .await
        .unwrap();
    assert_eq!(
        mock.execute(CountAudioSamples::new(&input, 48000))
            .await
            .unwrap(),
        48000
    );
    assert_eq!(
        mock.execute(MeasurePictureTiming::new(&input))
            .await
            .unwrap(),
        timing
    );
    assert_eq!(
        mock.execute(DetectAudibleSpan::new(&input, Duration::from_secs(5)))
            .await
            .unwrap(),
        AudibleSpan::NoSustainedAudio
    );
    let mut thumbnail = Vec::new();
    mock.execute(
        VideoThumbnail::new(&input, &mut thumbnail, 64, 32)
            .with_timestamp(Duration::from_millis(80)),
    )
    .await
    .unwrap();
    assert_eq!(thumbnail, b"preview");
    mock.execute(ExtractLastFrame::new(&input, &dir.path().join("end")))
        .await
        .unwrap();
    mock.execute(RenderAudio::new(
        &AudioMix::new([AudioClip::new(&input).with_gain_db(-6.)]),
        &dir.path().join("mix"),
    ))
    .await
    .unwrap();
    mock.execute(TrimVideo::new(&input, &dir.path().join("short"), 1))
        .await
        .unwrap();
    mock.execute(TrimVideoFrames::new(&input, &dir.path().join("one"), 1, 25))
        .await
        .unwrap();
    mock.execute(CopyVideoStream::new(
        &input,
        &dir.path().join("silent"),
        AudioMux::Remove,
    ))
    .await
    .unwrap();
    for expected in ["end", "mix", "short", "one", "silent"] {
        assert_eq!(
            std::fs::read(dir.path().join(expected)).unwrap(),
            expected.as_bytes()
        );
    }
    assert!(!input.exists());
    mock.verify().unwrap();
}
