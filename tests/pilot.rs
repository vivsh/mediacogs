use mediacogs::{Canvas, Font, ImageProcessor, MeasureText, RenderImage, RenderText, TextBox};

#[tokio::test]
async fn borrowed_and_file_fonts_render_the_measured_pixels() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/fonts/NotoSans.ttf");
    let bytes = std::fs::read(&path).unwrap();
    let processor = ImageProcessor::new();
    let text = "दिल्ली • Delhi";
    let mut reference = Vec::new();
    for font in [Font::file(&path), Font::bytes(&bytes)] {
        let layout = TextBox::tight().with_font(font);
        let size = processor
            .execute(MeasureText::new(layout, text))
            .await
            .unwrap();
        let mut out = vec![8];
        processor
            .execute(RenderText::new(layout, text, &mut out))
            .await
            .unwrap();
        let image = image::load_from_memory(&out).unwrap();
        assert_eq!(size, Canvas::exact(image.width(), image.height()));
        if !reference.is_empty() {
            assert_eq!(out, reference);
        }
        reference = out;
    }
    assert!(
        processor
            .execute(RenderImage::new(b"bad", &mut reference))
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
            Media::render_text(Fixture::bytes(b"title")).matching("greeting", |r| r.text() == "hi"),
        )
        .render_image(Reply::cancelled())
        .build()
        .unwrap();
    let mut out = vec![];
    mock.clone()
        .execute(RenderText::new(TextBox::tight(), "hi", &mut out))
        .await
        .unwrap();
    let mut next = vec![42];
    assert!(
        tokio::time::timeout(
            std::time::Duration::from_millis(2),
            mock.execute(RenderImage::new(&out, &mut next))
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
        let mock = MediaMock::builder().render_image(fixture).build().unwrap();
        assert!(
            mock.execute(RenderImage::blank(Canvas::exact(2, 2), &path))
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
    use mediacogs::{Clip, MediaProcessorOptions, ProbeMedia, RenderVideo};
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("frame.mp4");
    let mut png = Vec::new();
    ImageProcessor::new()
        .execute(RenderImage::blank(Canvas::exact(128, 72), &mut png))
        .await
        .unwrap();
    let media = MediaProcessorOptions::default().create().await.unwrap();
    media
        .execute(RenderVideo::new([Clip::image(&png, 1)], &output))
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
            Media::render_text(Fixture::bytes(b"title"))
                .matching("opening title", |r| r.text() == "Delhi"),
        )
        .build()
        .unwrap();
    let mut out = vec![5];
    let error = mock
        .clone()
        .execute(RenderText::new(TextBox::tight(), "secret input", &mut out))
        .await
        .unwrap_err();
    assert!(error.message().contains("opening title"));
    assert!(!error.message().contains("secret input"));
    assert_eq!(out, [5]);
    mock.execute(RenderText::new(TextBox::tight(), "Delhi", &mut out))
        .await
        .unwrap();
    assert_eq!(out, b"title");
    let calls = mock.calls().unwrap();
    assert_eq!(calls[0].operation, "media.render_text");
    assert!(!calls[0].matched && calls[1].matched);
    assert!(mock.verify().is_err());
}
