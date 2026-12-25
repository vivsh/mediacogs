//! Immutable manifest of supported package releases and their verified files.

/// A checksum-pinned package provisioned through [super::install].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Package {
    /// Paired FFmpeg and ffprobe executables for Apple Silicon macOS or GNU/Linux x86-64.
    Ffmpeg,
}

pub(super) struct File {
    pub name: &'static str,
    pub sha256: &'static str,
}

pub(super) struct Download {
    pub file: File,
    pub url: &'static str,
}

/// Identifies the complete set of files that must be verified before publication.
pub(super) enum Source {
    Direct(&'static [Download]),
    TarXz {
        archive: Download,
        members: &'static [File],
    },
}

pub(super) struct Release {
    pub directory: &'static str,
    pub source: Source,
}

impl Release {
    /// Returns the published files. A transport archive is not part of the installed package.
    pub fn files(&self) -> impl Iterator<Item = &File> {
        let (members, direct) = match &self.source {
            Source::Direct(files) => (&[][..], *files),
            Source::TarXz { members, .. } => (*members, &[][..]),
        };
        members.iter().chain(direct.iter().map(|item| &item.file))
    }
}

const MAC_FFMPEG: Release = Release {
    directory: "shaka-n8.1.2-2",
    source: Source::Direct(&[
        Download {
            url: "https://github.com/shaka-project/static-ffmpeg-binaries/releases/download/n8.1.2-2/ffmpeg-osx-arm64",
            file: File {
                name: "ffmpeg",
                sha256: "bae78d9849a6e99eadcc83872f4de68adbd149d0847290bbada612d25c12f15e",
            },
        },
        Download {
            url: "https://github.com/shaka-project/static-ffmpeg-binaries/releases/download/n8.1.2-2/ffprobe-osx-arm64",
            file: File {
                name: "ffprobe",
                sha256: "e510a6099182ab55ab062f7e29d3662e587a954a39d0bbae0c6aa3ad110b5478",
            },
        },
    ]),
};

pub(super) const LINUX_FFMPEG: Release = Release {
    directory: "jellyfin-ffmpeg_8.1.3-2_portable_linux64-gpl",
    source: Source::TarXz {
        archive: Download {
            url: "https://github.com/jellyfin/jellyfin-ffmpeg/releases/download/v8.1.3-2/jellyfin-ffmpeg_8.1.3-2_portable_linux64-gpl.tar.xz",
            file: File {
                name: "release.tar.xz",
                sha256: "1df84d04c4322902dba81c290508cdf3d89524d210b9fe03154bea6c4e3bfbb6",
            },
        },
        members: &[
            File {
                name: "ffmpeg",
                sha256: "c03a86655431dd0bc2412f0c98c9712445b63c17daee3a9a6e4008c962a56ad1",
            },
            File {
                name: "ffprobe",
                sha256: "72733c695f2445f61f79a7b6b68a02a05523c032f28f63649cdfdb2df8cb0622",
            },
        ],
    },
};

impl Package {
    /// Selects the pinned pair for this platform.
    pub(super) fn release(self) -> Option<&'static Release> {
        match (std::env::consts::OS, std::env::consts::ARCH) {
            ("macos", "aarch64") => Some(&MAC_FFMPEG),
            ("linux", "x86_64") if cfg!(target_env = "gnu") => Some(&LINUX_FFMPEG),
            _ => None,
        }
    }

    pub(super) fn trusted_host(self, host: &str) -> bool {
        matches!(
            host,
            "github.com" | "release-assets.githubusercontent.com" | "objects.githubusercontent.com"
        )
    }
}
