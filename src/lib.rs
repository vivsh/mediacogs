#![doc = include_str!("../README.md")]
mod body;
#[cfg(feature = "downloads")]
pub mod downloads;
/// Recovery and diagnostic information.
pub mod error;
mod processing;
mod redact;
mod staging;

pub(crate) use body::DiagnosticExcerpt;
pub(crate) use error::ErrorKind;
pub use error::MediaError;
#[cfg(feature = "ffmpeg")]
pub use processing::{AudioMix, MediaProcessor, Video};
pub use processing::{Canvas, Execute, Fit, Image, ImageProcessor, Layer, Rect, Request, Text};

/// Reusable still compositions and typed export requests.
pub mod image {
    pub use crate::processing::{
        EncodeImage, Image, ImageBase, ImageEncoding, ImageInput, ImageOutput, ImageSource,
        WriteImage,
    };
}

/// Independently shaped text and reusable layout controls.
pub mod text {
    pub use crate::processing::{Font, FontStyle, MeasureText, Text, TextBox, TextOverflow};
}

/// Exact canvases, fitting rules and relative sizes.
pub mod geometry {
    pub use crate::processing::{Anchor, Canvas, Fit, Framing, Rect, Size};
}
/// Picture sources, placement and alpha coverage.
pub mod layer {
    pub use crate::processing::{Blend, Content, Gradient, Layer, Mask, MaskChannel, Sizing};
    #[cfg(feature = "ffmpeg")]
    pub use crate::processing::{Easing, Motion};
}
/// Sound sources, effects, arrangements and delivery.
#[cfg(feature = "ffmpeg")]
pub mod audio {
    pub use crate::processing::{
        AudioClip, AudioEffect, AudioEncoding, AudioLoop, AudioMix, AudioTime, AudioTransition,
        FadeCurve, GainRamp, RenderAudio, samples,
    };
}
/// Primary picture sequences, editing and delivery.
#[cfg(feature = "ffmpeg")]
pub mod video {
    pub use crate::processing::{
        AudioMux, AudioOverrun, Clip, ClipAudio, ClipTiming, CopyVideoStream, Direction, Effect,
        Playback, Preset, RenderVideo, Still, Transition, TrimVideo, TrimVideoFrames, Video,
        VideoClip, VideoEncoding, VideoOutput,
    };
}
/// Plain timed interchange and caption tracks.
#[cfg(feature = "ffmpeg")]
pub mod subtitle {
    pub use crate::processing::{Cue, Highlight, SubtitleFormat, SubtitleTrack, TimedCue};
}
/// Measurements, inspection and extracted stills.
pub mod inspect {
    #[cfg(feature = "ffmpeg")]
    pub use crate::processing::{
        AudibleSpan, AudioDuration, AudioReport, AudioWaveform, ContactSheet, CountAudioSamples,
        DetectAudibleSpan, DetectBlackFrames, DetectFrozenFrames, DetectSceneChanges,
        DetectSilence, DurationBasis, ExtractFrames, ExtractLastFrame, InspectAudio, InspectVideo,
        Loudness, MeasureLoudness, MeasureMotion, MeasurePictureTiming, PictureTiming, SceneChange,
        VideoReport, VideoThumbnail, WaveformBin,
    };
    pub use crate::processing::{
        CompareFrames, FrameDifference, MediaInfo, MediaProfile, ProbeMedia, StreamInfo,
        StreamKind, ValidateMedia,
    };
}
#[cfg(feature = "testing")]
pub mod testing;
