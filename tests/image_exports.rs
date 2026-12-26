use ::image::{ImageEncoder, ImageFormat, Rgba, RgbaImage};
use mediacogs::{
    Canvas, Execute, Fit, Image, ImageProcessor, Layer, Rect, Text,
    error::Publication,
    image::{EncodeImage, WriteImage},
    text::TextBox,
};
use std::path::Path;

fn photo() -> Vec<u8> {
    let input = RgbaImage::from_fn(64, 48, |x, y| Rgba([x as u8 * 3, y as u8 * 4, 50, 230]));
    let mut bytes = Vec::new();
    ::image::codecs::png::PngEncoder::new(&mut bytes)
        .write_image(input.as_raw(), 64, 48, ::image::ExtendedColorType::Rgba8)
        .unwrap();
    bytes
}

async fn poster<P>(p: &P, original: &[u8], path: &Path) -> (Vec<u8>, Vec<u8>)
where
    P: for<'r> Execute<EncodeImage<'r>> + for<'r> Execute<WriteImage<'r>>,
{
    let plan = Image::open(original)
        .crop(Rect::new(0, 0, 54, 42))
        .fit(Fit::cover(128, 96))
        .layer(Text::new("दिल्ली • Delhi", TextBox::tight().font_size(14)));
    let png = p.execute(plan.png()).await.unwrap();
    let preview = p.execute(plan.webp().thumbnail(40, 40)).await.unwrap();
    p.execute(plan.jpeg(90).to_file(path)).await.unwrap();

    // Build the request before the output vector. Each write borrows it independently.
    let first_write = plan.png();
    let mut buffer = vec![99];
    p.execute(first_write.to_buffer(&mut buffer)).await.unwrap();
    assert_eq!(buffer, png);
    p.execute(plan.webp().thumbnail(40, 40).to_buffer(&mut buffer))
        .await
        .unwrap();
    assert_eq!(buffer, preview);

    assert_eq!(
        ::image::load_from_memory(&png)
            .unwrap()
            .to_rgba8()
            .dimensions(),
        (128, 96)
    );
    assert_eq!(
        ::image::load_from_memory(&preview)
            .unwrap()
            .to_rgba8()
            .dimensions(),
        (40, 30)
    );
    let file = std::fs::read(path).unwrap();
    assert_eq!(::image::guess_format(&file).unwrap(), ImageFormat::Jpeg);

    let err = p.execute(plan.png().to_file(path)).await.unwrap_err();
    assert_eq!(err.operation(), Some("write_image"));
    assert_eq!(err.publication(), Publication::NotCommitted);
    assert_eq!(
        err.diagnostic().unwrap().issue,
        mediacogs::error::Issue::TargetExists
    );
    assert_eq!(std::fs::read(path).unwrap(), file);

    let next = Image::open(png.as_slice());
    p.execute(next.png().to_buffer(&mut buffer)).await.unwrap();
    assert_eq!(buffer, png);
    (png, preview)
}

#[tokio::test]
async fn reusable_poster_and_direct_text_have_expected_geometry() {
    let dir = tempfile::tempdir().unwrap();
    let p = ImageProcessor::new();
    let source = photo();
    let (png, preview) = poster(&p, &source, &dir.path().join("poster")).await;
    assert_eq!(::image::guess_format(&png).unwrap(), ImageFormat::Png);
    assert_eq!(::image::guess_format(&preview).unwrap(), ImageFormat::WebP);
    let text = Text::new("नई दिल्ली", TextBox::tight());
    let extent = p.execute(text.measure()).await.unwrap();
    let card = p.execute(text.png()).await.unwrap();
    let raster = ::image::load_from_memory(&card).unwrap().to_rgba8();
    assert_eq!(raster.dimensions(), (extent.width, extent.height));
}

#[cfg(feature = "ffmpeg")]
#[tokio::test]
#[ignore = "requires local FFmpeg and ffprobe"]
async fn media_processor_matches_native_poster_and_thumbnails() {
    let dir = tempfile::tempdir().unwrap();
    let source = photo();
    let old = poster(&ImageProcessor::new(), &source, &dir.path().join("native")).await;
    let processor = mediacogs::MediaProcessor::system().await.unwrap();
    let new = poster(&processor, &source, &dir.path().join("media")).await;
    assert_eq!(new, old);
    let image = Image::open(&source);
    let bytes = ImageProcessor::new()
        .execute(image.png().thumbnail(32, 32))
        .await
        .unwrap();
    assert_eq!(
        bytes,
        processor
            .execute(image.png().thumbnail(32, 32))
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn failures_preserve_destination_and_report_request_identity() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing");
    let p = ImageProcessor::new();
    let plan = Image::open(&missing);
    let mut buffer = vec![55];
    for quality in [0, 101] {
        let err = p
            .execute(plan.jpeg(quality).to_buffer(&mut buffer))
            .await
            .unwrap_err();
        assert_eq!(err.kind(), mediacogs::error::ErrorKind::Validation);
        assert_eq!(err.operation(), Some("write_image"));
        assert_eq!(err.publication(), Publication::NotCommitted);
        assert_eq!(buffer, [55]);
    }
    let err = p.execute(plan.png().thumbnail(0, 64)).await.unwrap_err();
    assert_eq!(err.kind(), mediacogs::error::ErrorKind::Validation);
    assert_eq!(err.operation(), Some("encode_image"));
    assert_eq!(err.publication(), Publication::NotApplicable);

    let valid = Image::blank(Canvas::new(4, 4)).layer(Layer::color([80, 90, 100, 255]));
    for quality in [1, 100] {
        assert!(p.execute(valid.jpeg(quality)).await.is_ok());
    }
    let err = p
        .execute(valid.png().to_file(&missing.join("out.png")))
        .await
        .unwrap_err();
    assert_eq!(err.publication(), Publication::NotCommitted);
    assert!(!missing.exists());

    assert!(p.execute(plan.png().to_buffer(&mut buffer)).await.is_err());
    assert_eq!(buffer, [55]);
}

#[cfg(feature = "testing")]
#[tokio::test]
async fn reusable_requests_work_with_the_scripted_executor() {
    use mediacogs::{
        image::{ImageEncoding, ImageSource},
        testing::{Fixture, Media, MediaMock},
    };
    let mock = MediaMock::builder()
        .media(
            Media::encode_image(Fixture::bytes(vec![1, 2])).matching("PNG bytes", |r| {
                r.encoding() == ImageEncoding::Png
                    && matches!(r.source(), ImageSource::Image(i) if i.layers().len() == 1)
            }),
        )
        .media(
            Media::write_image(Fixture::bytes(vec![3, 4])).matching("small WebP", |r| {
                r.encode().bounds() == Some(Canvas::new(8, 6))
                    && r.encode().encoding() == ImageEncoding::WebP
            }),
        )
        .build()
        .unwrap();
    let plan = Image::open("not-opened.png").layer(Layer::color([50; 4]));
    let mut bytes = vec![9];
    assert_eq!(mock.execute(plan.png()).await.unwrap(), [1, 2]);
    mock.execute(plan.webp().thumbnail(8, 6).to_buffer(&mut bytes))
        .await
        .unwrap();
    assert_eq!(bytes, [3, 4]);
    assert_eq!(mock.calls().unwrap()[0].operation, "encode_image");
    assert_eq!(mock.calls().unwrap()[1].operation, "write_image");
    mock.verify().unwrap();
}
