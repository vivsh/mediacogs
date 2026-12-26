#![cfg(feature = "downloads")]

use mediacogs::downloads::{self, Package};

/// The top-level API installs both pinned executables and makes them runnable.
#[cfg(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(target_os = "linux", target_arch = "x86_64", target_env = "gnu")
))]
#[tokio::test]
#[ignore = "requires HTTPS access to the pinned FFmpeg distribution"]
async fn downloads_ffmpeg_pair() {
    let root = tempfile::tempdir().unwrap();
    let directory = downloads::install(Package::Ffmpeg, root.path())
        .await
        .unwrap();
    assert_eq!(
        downloads::install(Package::Ffmpeg, root.path())
            .await
            .unwrap(),
        directory
    );
    for name in ["ffmpeg", "ffprobe"] {
        let output = std::process::Command::new(directory.join(name))
            .arg("-version")
            .output()
            .unwrap();
        assert!(output.status.success(), "{name} cannot be executed");
        assert!(String::from_utf8_lossy(&output.stdout).starts_with(&format!("{name} version")));
    }

    #[cfg(feature = "ffmpeg")]
    {
        use mediacogs::{Canvas, ImageProcessor, Layer, video::VideoEncoding};
        let capabilities = tokio::process::Command::new(directory.join("ffmpeg"))
            .args(["-hide_banner", "-encoders"])
            .output()
            .await
            .unwrap();
        assert!(capabilities.status.success());
        if String::from_utf8_lossy(&capabilities.stdout).contains("libwebp_anim") {
            let p = mediacogs::MediaProcessor::with_tools(
                directory.join("ffmpeg"),
                directory.join("ffprobe"),
            )
            .await
            .unwrap();
            let mut png = Vec::new();
            ImageProcessor
                .execute(
                    mediacogs::Image::blank(Canvas::new(64, 64))
                        .png()
                        .to_buffer(&mut png),
                )
                .await
                .unwrap();
            let target = root.path().join("animation.webp");
            p.execute(
                mediacogs::Video::from_iter([mediacogs::video::Clip::Still(
                    mediacogs::video::Still::new(&png, 6),
                )])
                .fps(10)
                .layer(Layer::color([255, 0, 0, 255]).during(2..4))
                .file(&target, VideoEncoding::AnimatedWebP),
            )
            .await
            .unwrap();
            assert!(target.exists());
            println!("Pinned pair rendered animated WebP");
        }
    }
}
