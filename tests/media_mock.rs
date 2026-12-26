#![cfg(all(feature = "testing", feature = "ffmpeg"))]
use mediacogs::{
    audio::AudioClip,
    image::ImageInput,
    inspect::{
        AudibleSpan, AudioDuration, CountAudioSamples, DetectAudibleSpan, ExtractLastFrame,
        MeasurePictureTiming, MediaInfo, MediaProfile, PictureTiming, ProbeMedia, ValidateMedia,
        VideoThumbnail,
    },
    testing::{Fixture, Media, MediaMock},
    text::TextBox,
    video::{AudioMux, CopyVideoStream, TrimVideo, TrimVideoFrames},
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
                .matching("one clip", |req| req.video().sequence().len() == 1),
        )
        .audio_duration(Duration::from_secs(8))
        .write_image(Fixture::bytes(b"png fixture".to_vec()))
        .build()
        .unwrap();
    let local = &mock;
    local
        .execute(
            mediacogs::Video::from_iter([input.as_path()])
                .timing(mediacogs::video::ClipTiming::Duration)
                .mp4(&output),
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
        .execute(
            mediacogs::Image::open(ImageInput::File(&input))
                .png()
                .to_buffer(&mut buffer),
        )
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
            mediacogs::Video::from_iter([output.as_path()])
                .timing(mediacogs::video::ClipTiming::Duration)
                .mp4(&output)
        )
        .await
        .is_err()
    );
    assert_eq!(tokio::fs::read(&output).await.unwrap(), b"old");
    assert!(mock.verify().is_err());
    let mock = MediaMock::builder()
        .write_image(Fixture::file(temp.path().join("missing.png")))
        .build()
        .unwrap();
    let mut buffer = vec![42];
    assert!(
        mock.execute(
            mediacogs::Image::open(ImageInput::File(&output))
                .png()
                .to_buffer(&mut buffer)
        )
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
    let style = TextBox::tight().weight(700);
    let expected = Canvas::new(40, 20);
    let mock = MediaMock::builder()
        .media(
            Media::measure_text(expected).matching("title layout", move |r| {
                r.text() == "Hello" && r.layout() == &style
            }),
        )
        .media(Media::write_image(Fixture::bytes(b"card")).matching(
            "measured canvas and paint order",
            move |r| {
                matches!(r.encode().source(), mediacogs::image::ImageSource::Image(plan)
                    if plan.base() == mediacogs::image::ImageBase::Blank(expected)
                    && plan.layers() == [Layer::color([0, 0, 0, 255]), Layer::text("Hello", style)])
            },
        ))
        .media(
            Media::render_video(Fixture::bytes(b"movie")).matching("timed title", {
                let path = path.clone();
                move |r| {
                    r.video().sequence().iter().map(|(_, clip)| clip).eq([
                        &mediacogs::video::Still::new(&b"card"[..], 1).into(),
                        &mediacogs::video::VideoClip::new(&path).into(),
                    ]) && r.video().get_canvas() == Some(expected)
                        && r.video().get_fps() == 30
                        && r.video().layers() == [Layer::text("Hello", style).during(1..30)]
                }
            }),
        )
        .build()
        .unwrap();
    let local = &mock;
    let canvas = local
        .execute(Text::new("Hello", style).measure())
        .await
        .unwrap();
    let mut card = Vec::new();
    local
        .execute(
            mediacogs::Image::blank(canvas)
                .layer(Layer::color([0, 0, 0, 255]))
                .layer(Layer::text("Hello", style))
                .png()
                .to_buffer(&mut card),
        )
        .await
        .unwrap();
    local
        .execute(
            mediacogs::Video::from_iter([
                mediacogs::video::Clip::Still(mediacogs::video::Still::new(&card[..], 1)),
                mediacogs::video::Clip::Video(mediacogs::video::VideoClip::new(&path)),
            ])
            .canvas(canvas)
            .fps(30)
            .layer(Layer::text("Hello", style).during(1..30))
            .mp4(&out),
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
                .matching("primary picture", |r| r.expected() == MediaProfile::Video),
        )
        .media(
            Media::count_audio_samples(48000).matching("sample clock", |r| r.at_rate_hz() == 48000),
        )
        .measure_picture_timing(timing)
        .detect_audible_span(AudibleSpan::NoSustainedAudio)
        .media(
            Media::video_thumbnail(Fixture::bytes(b"preview"))
                .matching("time", |r| r.get_timestamp() == Duration::from_millis(80)),
        )
        .extract_last_frame(Fixture::bytes(b"end"))
        .media(
            Media::render_audio(Fixture::bytes(b"mix"))
                .matching("gain", |r| r.mix().sequence()[0].1.get_gain_db() == -6.0),
        )
        .trim_video(Fixture::bytes(b"short"))
        .media(
            Media::trim_video_frames(Fixture::bytes(b"one"))
                .matching("frames", |r| r.frames() == 1),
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
        VideoThumbnail::new(&input, 64, 32, &mut thumbnail).timestamp(Duration::from_millis(80)),
    )
    .await
    .unwrap();
    assert_eq!(thumbnail, b"preview");
    mock.execute(ExtractLastFrame::new(&input, &dir.path().join("end")))
        .await
        .unwrap();
    mock.execute(
        (AudioMix::from_iter([AudioClip::new(&input).gain_db(-6.)])).wav(&dir.path().join("mix")),
    )
    .await
    .unwrap();
    mock.execute(TrimVideo::new(
        &input,
        std::time::Duration::from_secs(1),
        &dir.path().join("short"),
    ))
    .await
    .unwrap();
    mock.execute(TrimVideoFrames::new(&input, 1, 25, &dir.path().join("one")))
        .await
        .unwrap();
    mock.execute(CopyVideoStream::new(
        &input,
        AudioMux::Remove,
        &dir.path().join("silent"),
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

#[tokio::test]
async fn observations_use_typed_replies_and_borrow_the_original_request() {
    use mediacogs::inspect::{
        AudioReport, AudioWaveform, CompareFrames, FrameDifference, InspectAudio, InspectVideo,
        SceneChange, VideoReport, WaveformBin,
    };
    use std::path::Path;

    let path = Path::new("unopened.mp4");
    let change = SceneChange {
        frame: 8,
        score: 0.7,
    };
    let bin = WaveformBin {
        min: -0.25,
        max: 0.5,
    };
    let video = VideoReport {
        fps: 12,
        scene_changes: Some(vec![change]),
        black_frames: None,
        frozen_frames: None,
        motion: None,
    };
    let audio = AudioReport {
        waveform: Some(vec![bin]),
        silence: None,
        loudness: None,
    };
    let difference = FrameDifference {
        red: 1.0,
        green: 2.0,
        blue: 3.0,
        alpha: 4.0,
    };
    let mock = MediaMock::builder()
        .media(
            Media::inspect_video(video.clone()).matching("scene request", |r| {
                r.input() == Path::new("unopened.mp4")
                    && r.get_fps() == 12
                    && r.get_scene_changes() == Some(0.4)
                    && r.get_motion().is_none()
            }),
        )
        .media(
            Media::inspect_audio(audio.clone()).matching("waveform request", |r| {
                r.get_waveform() == Some(1) && !r.get_loudness()
            }),
        )
        .audio_waveform(vec![bin])
        .compare_frames(difference)
        .build()
        .unwrap();

    assert_eq!(
        mock.execute(InspectVideo::new(path).fps(12).scene_changes(0.4))
            .await
            .unwrap(),
        video,
    );
    assert_eq!(
        mock.execute(InspectAudio::new(path).waveform(1))
            .await
            .unwrap(),
        audio,
    );
    assert_eq!(
        mock.execute(AudioWaveform::new(path, 1)).await.unwrap(),
        [bin]
    );
    assert_eq!(
        mock.execute(CompareFrames::new(path, path)).await.unwrap(),
        difference
    );
    mock.verify().unwrap();
}
