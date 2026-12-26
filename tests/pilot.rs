use mediacogs::{
    Canvas, ImageProcessor, Text,
    text::{Font, TextBox},
};

#[tokio::test]
async fn borrowed_and_file_fonts_render_the_measured_pixels() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/fonts/NotoSans.ttf");
    let bytes = std::fs::read(&path).unwrap();
    let processor = ImageProcessor::new();
    let text = "दिल्ली • Delhi";
    let mut reference = Vec::new();
    for font in [Font::file(&path), Font::bytes(&bytes)] {
        let layout = TextBox::tight().font(font);
        let size = processor
            .execute(Text::new(text, layout).measure())
            .await
            .unwrap();
        let mut out = vec![8];
        processor
            .execute(mediacogs::Text::new(text, layout).png().to_buffer(&mut out))
            .await
            .unwrap();
        let image = image::load_from_memory(&out).unwrap();
        assert_eq!(size, Canvas::new(image.width(), image.height()));
        if !reference.is_empty() {
            assert_eq!(out, reference);
        }
        reference = out;
    }
    assert!(
        processor
            .execute(
                mediacogs::Image::open(b"bad")
                    .png()
                    .to_buffer(&mut reference)
            )
            .await
            .is_err()
    );
    assert!(reference.starts_with(b"\x89PNG"));
}

#[cfg(feature = "testing")]
#[tokio::test(start_paused = true)]
async fn standalone_media_preserves_order_and_cancellation() {
    use mediacogs::testing::{Fixture, Media, MediaMock, Reply};
    let mock = MediaMock::builder()
        .media(
            Media::write_image(Fixture::bytes(b"title")).matching("greeting", |r| matches!(r.encode().source(), mediacogs::image::ImageSource::Text(text) if text.text() == "hi")),
        )
        .write_image(Reply::cancelled())
        .build()
        .unwrap();
    let mut out = vec![];
    mock.clone()
        .execute(
            mediacogs::Text::new("hi", TextBox::tight())
                .png()
                .to_buffer(&mut out),
        )
        .await
        .unwrap();
    let mut next = vec![42];
    assert!(
        tokio::time::timeout(
            std::time::Duration::from_millis(2),
            mock.execute(mediacogs::Image::open(&out).png().to_buffer(&mut next))
        )
        .await
        .is_err()
    );
    assert_eq!(out, b"title");
    assert_eq!(next, [42]);
    assert_eq!(mock.calls().unwrap().len(), 2);
    mock.verify().unwrap();
}

#[cfg(feature = "testing")]
#[tokio::test]
async fn missing_fixture_and_collision_are_verification_failures() {
    use mediacogs::testing::{Fixture, MediaMock};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("taken.png");
    std::fs::write(&path, b"original").unwrap();
    for fixture in [
        Fixture::file(dir.path().join("missing")),
        Fixture::bytes(b"title"),
    ] {
        let mock = MediaMock::builder().write_image(fixture).build().unwrap();
        assert!(
            mock.execute(
                mediacogs::Image::blank(Canvas::new(2, 2))
                    .png()
                    .to_file(&path)
            )
            .await
            .is_err()
        );
        assert!(mock.verify().is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"original");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}

#[cfg(feature = "ffmpeg")]
#[tokio::test]
#[ignore = "requires FFmpeg and ffprobe"]
async fn one_frame_is_one_frame() {
    use mediacogs::inspect::ProbeMedia;
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("frame.mp4");
    let mut png = Vec::new();
    ImageProcessor::new()
        .execute(
            mediacogs::Image::blank(Canvas::new(128, 72))
                .png()
                .to_buffer(&mut png),
        )
        .await
        .unwrap();
    let media = mediacogs::MediaProcessor::system().await.unwrap();
    media
        .execute(
            mediacogs::Video::from_iter([mediacogs::video::Clip::Still(
                mediacogs::video::Still::new(&png, 1),
            )])
            .mp4(&output),
        )
        .await
        .unwrap();
    let info = media.execute(ProbeMedia::new(&output)).await.unwrap();
    assert_eq!(info.picture().unwrap().frame_count, Some(1));
    assert!(info.audio().is_none());
}

#[cfg(feature = "testing")]
#[tokio::test]
async fn wrong_text_does_not_advance_a_shared_plan() {
    use mediacogs::testing::{Fixture, Media, MediaMock};
    let mock = MediaMock::builder()
        .media(
            Media::write_image(Fixture::bytes(b"title"))
                .matching("opening title", |r| matches!(r.encode().source(), mediacogs::image::ImageSource::Text(text) if text.text() == "Delhi")),
        )
        .build()
        .unwrap();
    let mut out = vec![5];
    let error = mock
        .clone()
        .execute(
            mediacogs::Text::new("secret input", TextBox::tight())
                .png()
                .to_buffer(&mut out),
        )
        .await
        .unwrap_err();
    assert!(error.message().contains("opening title"));
    assert!(!error.message().contains("secret input"));
    assert_eq!(out, [5]);
    mock.execute(
        mediacogs::Text::new("Delhi", TextBox::tight())
            .png()
            .to_buffer(&mut out),
    )
    .await
    .unwrap();
    assert_eq!(out, b"title");
    let calls = mock.calls().unwrap();
    assert_eq!(calls[0].operation, "write_image");
    assert!(!calls[0].matched && calls[1].matched);
    assert!(mock.verify().is_err());
}
