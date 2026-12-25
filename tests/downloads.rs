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
}
