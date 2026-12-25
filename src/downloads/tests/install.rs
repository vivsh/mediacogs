use super::*;
use crate::downloads::catalog::LINUX_FFMPEG;

const PAIR: Release = Release {
    directory: "test-tools",
    source: Source::Direct(&[
        Download {
            url: "https://example.test/ffmpeg",
            file: File {
                name: "ffmpeg",
                sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            },
        },
        Download {
            url: "https://example.test/ffprobe",
            file: File {
                name: "ffprobe",
                sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            },
        },
    ]),
};

/// Concurrent installers converge on a complete, checksum-verified directory.
#[tokio::test]
async fn concurrent_installers_reuse_verified_release() {
    let root = tempfile::tempdir().unwrap();
    let package = Package::Ffmpeg;
    let download = async |_: &Download, path: &Path| {
        tokio::fs::write(path, b"abc")
            .await
            .map_err(|e| package.io("write mock tools", e))
    };
    let (a, b) = tokio::join!(
        provision(package, &PAIR, root.path(), &download),
        provision(package, &PAIR, root.path(), &download)
    );
    let a = a.unwrap();
    assert_eq!(a, b.unwrap());
    assert_eq!(std::fs::read(a.join("ffmpeg")).unwrap(), b"abc");
    assert_eq!(std::fs::read(a.join("ffprobe")).unwrap(), b"abc");
    assert_eq!(root.path().read_dir().unwrap().count(), 1);
}

#[cfg(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(target_os = "linux", target_arch = "x86_64", target_env = "gnu")
))]
/// A damaged published package is reported with its filename and left available for inspection.
#[tokio::test]
async fn damaged_install_does_not_fetch_or_overwrite() {
    let root = tempfile::tempdir().unwrap();
    let path = root
        .path()
        .join(Package::Ffmpeg.release().unwrap().directory);
    std::fs::create_dir(&path).unwrap();
    std::fs::write(path.join("ffmpeg"), b"tampered").unwrap();
    let error = install(Package::Ffmpeg, root.path()).await.unwrap_err();
    assert_eq!(error.operation(), Some("install_package"));
    assert_eq!(error.kind(), ErrorKind::InvalidResponse);
    assert!(error.to_string().contains("ffmpeg"));
    assert_eq!(std::fs::read(path.join("ffmpeg")).unwrap(), b"tampered");
}

/// A bad hash rejects the package before publication and removes the staging directory.
#[tokio::test]
async fn bad_digest_prevents_publication() {
    let root = tempfile::tempdir().unwrap();
    let package = Package::Ffmpeg;
    let error = provision(package, &PAIR, root.path(), async |_, path| {
        tokio::fs::write(path, b"wrong")
            .await
            .map_err(|e| package.io("write partial mock", e))
    })
    .await
    .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidResponse);
    assert_eq!(root.path().read_dir().unwrap().count(), 0);
}

/// A failed transfer after writing staged data returns its evidence and publishes nothing.
#[tokio::test]
async fn partial_transfer_preserves_diagnostic() {
    let root = tempfile::tempdir().unwrap();
    let package = Package::Ffmpeg;
    let error = provision(package, &PAIR, root.path(), async |_, path| {
        tokio::fs::write(path, b"a")
            .await
            .map_err(|e| package.io("write partial mock", e))?;
        Err(package.error(ErrorKind::Transport, "fixture connection closed"))
    })
    .await
    .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Transport);
    assert!(error.to_string().contains("fixture connection closed"));
    assert_eq!(root.path().read_dir().unwrap().count(), 0);
}

/// An incomplete package that appears before publishing is preserved and rejected.
#[tokio::test]
async fn keeps_an_incomplete_competing_directory() {
    let root = tempfile::tempdir().unwrap();
    let package = Package::Ffmpeg;
    let target = root.path().join(PAIR.directory);
    let error = provision(package, &PAIR, root.path(), async |_, path| {
        tokio::fs::write(path, b"abc")
            .await
            .map_err(|e| package.io("write mock tools", e))?;
        if path.ends_with("ffprobe") {
            return Ok(());
        }
        tokio::fs::create_dir(&target)
            .await
            .map_err(|e| package.io("create competing release", e))?;
        tokio::fs::write(target.join("sentinel"), b"original")
            .await
            .map_err(|e| package.io("write sentinel", e))
    })
    .await
    .unwrap_err();
    assert!(error.to_string().contains("ffmpeg"));
    assert_eq!(std::fs::read(target.join("sentinel")).unwrap(), b"original");
    assert!(!target.join("ffmpeg").exists());
}

/// Even a member with the exact executable name cannot extract a symlink.
#[test]
fn archive_rejects_links() {
    let dir = tempfile::tempdir().unwrap();
    let mut archive = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(tar::EntryType::Symlink);
    header.set_mode(0o755);
    header.set_size(0);
    archive
        .append_link(&mut header, "ffmpeg", "../../other")
        .unwrap();
    let Source::TarXz { members, .. } = LINUX_FFMPEG.source else {
        panic!("expected archive")
    };
    let error = extract_entries(
        Package::Ffmpeg,
        dir.path(),
        &*archive.into_inner().unwrap(),
        members,
    )
    .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidResponse);
    assert_eq!(dir.path().read_dir().unwrap().count(), 0);
}

/// The published Linux archive and its member checksums can be verified from any host.
#[tokio::test]
#[ignore = "requires HTTPS access to the pinned Linux distribution"]
async fn versioned_linux_release_matches_all_pins() {
    let root = tempfile::tempdir().unwrap();
    let package = Package::Ffmpeg;
    let client = client(package).unwrap();
    let directory = provision(
        package,
        &LINUX_FFMPEG,
        root.path(),
        async |download, path| fetch(package, &client, download.url, path).await,
    )
    .await
    .unwrap();
    assert!(directory.join("ffmpeg").is_file());
    assert!(directory.join("ffprobe").is_file());
    assert!(!directory.join("release.tar.xz").exists());
}

#[test]
fn trusted_hosts_are_exact_and_include_the_pinned_origins() {
    let p = Package::Ffmpeg;
    for host in [
        "github.com",
        "release-assets.githubusercontent.com",
        "objects.githubusercontent.com",
    ] {
        assert!(p.trusted_host(host));
    }
    for host in ["github.com.example.org", "www.github.com", "example.org"] {
        assert!(!p.trusted_host(host));
    }
}

/// A partially written file must stay private even if the transfer is dropped.
#[tokio::test]
async fn cancelled_transfer_removes_staged_files() {
    let root = tempfile::tempdir().unwrap();
    let started = std::cell::Cell::new(false);
    let package = Package::Ffmpeg;
    tokio::time::timeout(Duration::from_secs(5), async {
        tokio::select! {
            result = provision(package,&PAIR,root.path(),async |_,path| {
                tokio::fs::write(path,b"partial").await.unwrap();
                started.set(true);
                std::future::pending().await
            }) => panic!("unexpected completion {result:?}"),
            () = async { while !started.get() {tokio::task::yield_now().await;} } => {}
        }
        while root.path().read_dir().unwrap().next().is_some() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn installed_executables_require_regular_files_and_execute_permission() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = tempfile::tempdir().unwrap();
    let executable = dir.path().join("ffmpeg");
    tokio::fs::write(&executable, b"abc").await.unwrap();
    tokio::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o644))
        .await
        .unwrap();
    let err = verify(Package::Ffmpeg, &PAIR, dir.path())
        .await
        .unwrap_err();
    assert!(err.message().contains("execute permission"));
    tokio::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755))
        .await
        .unwrap();
    symlink(&executable, dir.path().join("ffprobe")).unwrap();
    let err = verify(Package::Ffmpeg, &PAIR, dir.path())
        .await
        .unwrap_err();
    assert!(err.message().contains("ffprobe"));
    assert_eq!(err.kind(), ErrorKind::InvalidResponse);
}
