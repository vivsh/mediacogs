mod blend;
mod canvas;
mod client;
mod compare;
mod diagnostic;
mod image;
mod image_export;
mod image_processor;
mod layer;
mod layer_transform;
mod lossless_jpeg;
mod mask;
mod probe;
mod publish;
mod render_text;
mod still;
mod still_codec;
mod text_effects;
mod text_layout;
mod thumbnail;

#[cfg(feature = "ffmpeg")]
mod audio;
#[cfg(feature = "ffmpeg")]
mod audio_mix;
#[cfg(feature = "ffmpeg")]
mod encoding;
#[cfg(feature = "ffmpeg")]
mod inspection;
#[cfg(feature = "ffmpeg")]
mod last_frame;
#[cfg(feature = "ffmpeg")]
mod motion;
#[cfg(feature = "ffmpeg")]
mod picture_effect;
#[cfg(feature = "ffmpeg")]
mod playback;
#[cfg(feature = "ffmpeg")]
mod probe_tools;
#[cfg(feature = "ffmpeg")]
mod processor;
#[cfg(feature = "ffmpeg")]
mod render_audio;
#[cfg(feature = "ffmpeg")]
mod render_video;
#[cfg(feature = "ffmpeg")]
mod review;
#[cfg(feature = "ffmpeg")]
mod still_clip;
#[cfg(feature = "ffmpeg")]
mod subtitles;
#[cfg(feature = "ffmpeg")]
mod tools;
#[cfg(feature = "ffmpeg")]
mod video;
#[cfg(feature = "ffmpeg")]
mod video_audio;
#[cfg(feature = "ffmpeg")]
mod video_composition;
#[cfg(feature = "ffmpeg")]
mod video_edits;
#[cfg(feature = "ffmpeg")]
mod video_thumbnail;

pub use blend::Blend;
pub use canvas::Canvas;
pub use client::{Execute, Request};
pub use compare::{CompareFrames, FrameDifference};
pub use diagnostic::{Diagnostic, InputLocation, Issue, Stage, Tool};
pub use image::{Fit, Framing, Image, ImageBase, Rect};
pub use image_export::{EncodeImage, ImageSource, WriteImage};
pub use image_processor::{ImageEncoding, ImageInput, ImageOutput, ImageProcessor};
pub use layer::{Anchor, Content, Font, Gradient, Layer, Size, Sizing};
pub use mask::{Mask, MaskChannel};
pub use probe::{MediaInfo, MediaProfile, ProbeMedia, StreamInfo, StreamKind, ValidateMedia};
pub use render_text::{FontStyle, MeasureText, Text, TextBox, TextOverflow};
#[cfg(feature = "ffmpeg")]
pub use {
    audio::{AudibleSpan, DetectAudibleSpan},
    audio_mix::{
        AudioClip, AudioEffect, AudioEncoding, AudioLoop, AudioMix, AudioTime, AudioTransition,
        FadeCurve, GainRamp, RenderAudio, samples,
    },
    encoding::{Preset, VideoEncoding},
    inspection::{
        AudioReport, AudioWaveform, DetectBlackFrames, DetectFrozenFrames, DetectSceneChanges,
        DetectSilence, InspectAudio, InspectVideo, Loudness, MeasureLoudness, MeasureMotion,
        SceneChange, VideoReport, WaveformBin,
    },
    last_frame::ExtractLastFrame,
    motion::{Easing, Motion},
    picture_effect::Effect,
    playback::Playback,
    probe_tools::{
        AudioDuration, CountAudioSamples, DurationBasis, MeasurePictureTiming, PictureTiming,
    },
    processor::MediaProcessor,
    render_video::{
        Clip, ClipAudio, ClipTiming, RenderVideo, Still, Video, VideoClip, VideoOutput,
    },
    review::{ContactSheet, ExtractFrames},
    subtitles::{Cue, Highlight, SubtitleFormat, SubtitleTrack, TimedCue},
    video::{AudioMux, AudioOverrun, CopyVideoStream, TrimVideo, TrimVideoFrames},
    video_edits::{Direction, Transition},
    video_thumbnail::VideoThumbnail,
};

#[cfg(all(feature = "ffmpeg", feature = "testing"))]
pub(crate) use publish::publish as publish_output;
#[cfg(feature = "testing")]
pub(crate) use {diagnostic::io_error, publish::render as publish_fixture};
