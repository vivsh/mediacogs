//! Borrowed audio composition shared by standalone and movie requests.
use super::image::invalid;
use crate::MediaError;
use std::{
    ops::Range,
    path::{Path, PathBuf},
    time::Duration,
};

/// Position or extent on the 48 kHz stereo mix clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioTime {
    /// Converted to the nearest sample, ties up.
    Duration(Duration),
    /// An exact sample boundary.
    Samples(u64),
}
impl From<Duration> for AudioTime {
    fn from(t: Duration) -> Self {
        Self::Duration(t)
    }
}
impl AudioTime {
    pub(super) fn resolve(self, op: &'static str) -> Result<u64, MediaError> {
        let n = match self {
            Self::Samples(n) => u128::from(n),
            Self::Duration(d) => (d.as_nanos() * 48000 + 500_000_000) / 1_000_000_000,
        };
        if n > i64::MAX as u128 {
            return Err(invalid(op, "audio time exceeds signed sample clock"));
        }
        Ok(n as u64)
    }
}
/// Finite source repetition. Period and selection have different trim order.
#[derive(Clone, Copy, Debug)]
pub enum AudioLoop {
    /// Repeat a verified source prefix before selecting an exact range.
    First(AudioTime),
    /// Repeat the trimmed sound to the specified length.
    Selected(AudioTime),
    /// Overlap successive copies of the selected sound.
    Seamless {
        /// Total rendered length.
        duration: AudioTime,
        /// Linear crossfade between copies.
        overlap: AudioTime,
    },
}
/// Envelope on a crossfade.
#[derive(Clone, Copy, Debug, Default)]
pub enum FadeCurve {
    /// Constant amplitude for identical signals.
    #[default]
    Linear,
    /// Quarter sine envelopes for unrelated signals.
    EqualPower,
}
/// An overlap at one sequential audio boundary.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub enum AudioTransition {
    /// Consume the overlap once.
    Crossfade {
        /// Positive length fitting both adjacent sources.
        duration: AudioTime,
        /// Amplitude curve.
        curve: FadeCurve,
    },
}
impl AudioTransition {
    /// Linear crossfade at a clip boundary.
    pub fn crossfade(duration: impl Into<AudioTime>) -> Self {
        Self::Crossfade {
            duration: duration.into(),
            curve: FadeCurve::Linear,
        }
    }
}
/// Ordered processing. Frequencies are Hz, gain and peak settings are dB.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub enum AudioEffect<'a> {
    /// Convolve with up to ten seconds of stereo impulse response.
    Reverb {
        /// Local impulse file.
        impulse: &'a Path,
        /// Wet fraction in the unit interval.
        wet: f32,
    },
    /// Remove frequencies below the cutoff.
    HighPass {
        /// Cutoff in Hz.
        hz: u32,
    },
    /// Remove frequencies above the cutoff.
    LowPass {
        /// Cutoff in Hz.
        hz: u32,
    },
    /// Peaking filter.
    Equalizer {
        /// Center frequency.
        hz: u32,
        /// Positive quality factor.
        q: f32,
        /// Gain in dB.
        gain_db: f32,
    },
    /// Dynamics compression.
    Compressor {
        /// Threshold in dB.
        threshold_db: f32,
        /// Ratio between 1 and 20.
        ratio: f32,
        /// Attack time.
        attack: Duration,
        /// Release time.
        release: Duration,
    },
    /// Peak ceiling with latency compensation.
    Limiter {
        /// Ceiling in dB.
        peak_db: f32,
    },
    /// Integrated loudness target and true-peak ceiling.
    Normalize {
        /// Integrated loudness in LUFS.
        lufs: f32,
        /// Ceiling in dBTP.
        true_peak_db: f32,
    },
    /// Change playback speed while preserving pitch, on clips only.
    Tempo {
        /// Multiplier from 0.5 through 2.
        factor: f64,
    },
    /// Transpose with duration compensation.
    Pitch {
        /// Signed semitones within one octave.
        semitones: f64,
    },
    /// Delayed reflection bounded to the clip length.
    Echo {
        /// Reflection delay.
        delay: Duration,
        /// Linear attenuation.
        decay: f32,
    },
}
/// One source, without a destination or timeline position.
#[derive(Clone, Debug)]
pub struct AudioClip<'a> {
    /// Source path.
    pub input: &'a Path,
    /// Exact selection, ending before the given boundary.
    pub trim: Option<Range<AudioTime>>,
    /// Optional loop instruction.
    pub repeat: Option<AudioLoop>,
    /// Upper bound that accepts an earlier end of file.
    pub max_duration: Option<AudioTime>,
    /// Initial gain in dB.
    pub gain_db: f32,
    /// Local entry fade.
    pub fade_in: AudioTime,
    /// Local exit fade.
    pub fade_out: AudioTime,
    /// Ordered automation relative to playback start.
    pub ramps: Vec<GainRamp>,
    /// Filters before gain and fades.
    pub effects: Vec<AudioEffect<'a>>,
}
impl<'a> From<&'a Path> for AudioClip<'a> {
    fn from(p: &'a Path) -> Self {
        Self::new(p)
    }
}
impl<'a> From<&'a PathBuf> for AudioClip<'a> {
    fn from(p: &'a PathBuf) -> Self {
        Self::new(p)
    }
}
impl<'a> AudioClip<'a> {
    /// Select the whole local recording at unity gain.
    pub fn new(input: &'a Path) -> Self {
        Self {
            input,
            trim: None,
            repeat: None,
            max_duration: None,
            gain_db: 0.,
            fade_in: AudioTime::Samples(0),
            fade_out: AudioTime::Samples(0),
            ramps: vec![],
            effects: vec![],
        }
    }
    /// Require this exact half-open selection.
    pub fn with_trim<T: Into<AudioTime>>(mut self, range: Range<T>) -> Self {
        self.trim = Some(range.start.into()..range.end.into());
        self
    }
    /// Cap the selected audio, accepting an earlier EOF.
    pub fn with_max_duration(mut self, d: impl Into<AudioTime>) -> Self {
        self.max_duration = Some(d.into());
        self
    }
    /// Repeat a verified prefix before applying the required trim.
    pub fn with_loop_period(mut self, d: impl Into<AudioTime>) -> Self {
        self.repeat = Some(AudioLoop::First(d.into()));
        self
    }
    /// Repeat the selection for a finite duration.
    pub fn with_loop_for(mut self, d: impl Into<AudioTime>) -> Self {
        self.repeat = Some(AudioLoop::Selected(d.into()));
        self
    }
    /// Repeat the selected audio with a linear overlap.
    pub fn with_seamless_loop(
        mut self,
        duration: impl Into<AudioTime>,
        overlap: impl Into<AudioTime>,
    ) -> Self {
        self.repeat = Some(AudioLoop::Seamless {
            duration: duration.into(),
            overlap: overlap.into(),
        });
        self
    }
    /// Set initial gain from -96 to 24 dB.
    pub fn with_gain_db(mut self, db: f32) -> Self {
        self.gain_db = db;
        self
    }
    /// Fade from silence.
    pub fn with_fade_in(mut self, d: impl Into<AudioTime>) -> Self {
        self.fade_in = d.into();
        self
    }
    /// Fade to silence.
    pub fn with_fade_out(mut self, d: impl Into<AudioTime>) -> Self {
        self.fade_out = d.into();
        self
    }
    /// Add one ordered gain change.
    pub fn with_gain_ramp(mut self, ramp: GainRamp) -> Self {
        self.ramps.push(ramp);
        self
    }
    /// Append a filter in signal order.
    pub fn with_effect(mut self, fx: AudioEffect<'a>) -> Self {
        self.effects.push(fx);
        self
    }
}
/// Reusable sound instructions. Default starts with no sequential sources.
#[derive(Clone, Debug, Default)]
pub struct AudioMix<'a> {
    pub(super) clips: Vec<AudioClip<'a>>,
    pub(super) placements: Vec<(AudioTime, AudioClip<'a>)>,
    pub(super) transitions: Vec<(usize, AudioTransition)>,
    pub(super) effects: Vec<AudioEffect<'a>>,
}
impl<'a> AudioMix<'a> {
    /// Join sounds in order. Additional positioned sounds play in parallel.
    pub fn new(clips: impl IntoIterator<Item = impl Into<AudioClip<'a>>>) -> Self {
        Self {
            clips: clips.into_iter().map(Into::into).collect(),
            ..Self::default()
        }
    }
    /// Add one independent sound at a position on the final clock.
    pub fn with_clip_at(
        mut self,
        time: impl Into<AudioTime>,
        clip: impl Into<AudioClip<'a>>,
    ) -> Self {
        self.placements.push((time.into(), clip.into()));
        self
    }
    /// Set one overlap between sequential clips at a zero-based boundary.
    pub fn with_transition_after(mut self, index: usize, t: AudioTransition) -> Self {
        self.transitions.push((index, t));
        self
    }
    /// Process this mix before combining with embedded video sound.
    pub fn with_effect(mut self, fx: AudioEffect<'a>) -> Self {
        self.effects.push(fx);
        self
    }
    /// Inspect sequential sounds.
    pub fn clips(&self) -> &[AudioClip<'a>] {
        &self.clips
    }
    /// Inspect parallel sounds in insertion order.
    pub fn placements(&self) -> &[(AudioTime, AudioClip<'a>)] {
        &self.placements
    }
    /// Inspect the ordered filters.
    pub fn effects(&self) -> &[AudioEffect<'a>] {
        &self.effects
    }
    /// Inspect boundary instructions.
    pub fn transitions(&self) -> &[(usize, AudioTransition)] {
        &self.transitions
    }
}
/// Standalone output independent of filename extension.
#[derive(Debug, Clone, Copy, Default)]
pub enum AudioEncoding {
    /// 48 kHz stereo 24-bit PCM WAV.
    #[default]
    WavPcm24,
    /// 48 kHz stereo MP3.
    Mp3 {
        /// MPEG-1 Layer III bitrate.
        bitrate_kbps: u16,
    },
}
/// Render a borrowed mix to a new file.
#[derive(Debug, Clone)]
pub struct RenderAudio<'a> {
    /// Shared composition.
    pub mix: &'a AudioMix<'a>,
    /// New destination.
    pub output: &'a Path,
    /// Output format.
    pub encoding: AudioEncoding,
}
impl<'a> RenderAudio<'a> {
    /// Create a peak-limited PCM24 render.
    pub fn new(mix: &'a AudioMix<'a>, output: &'a Path) -> Self {
        Self {
            mix,
            output,
            encoding: AudioEncoding::default(),
        }
    }
    /// Set the output encoding.
    pub fn with_encoding(mut self, encoding: AudioEncoding) -> Self {
        self.encoding = encoding;
        self
    }
}
/// Gain change measured from the start of a placement.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct GainRamp {
    /// Placement-relative start.
    pub start_sample: u64,
    /// Ramp length, zero for a step.
    pub duration_samples: u64,
    /// Initial gain.
    pub from_db: f32,
    /// Final gain.
    pub to_db: f32,
}
impl GainRamp {
    /// Convert placement-relative times with nearest-sample rounding.
    pub fn from_durations(
        start: Duration,
        length: Duration,
        from_db: f32,
        to_db: f32,
    ) -> Result<Self, MediaError> {
        Ok(Self::new(
            AudioTime::from(start).resolve("gain_ramp")?,
            AudioTime::from(length).resolve("gain_ramp")?,
            from_db,
            to_db,
        ))
    }
    /// Construct a step or ramp on the 48 kHz clock.
    pub fn new(start_sample: u64, duration_samples: u64, from_db: f32, to_db: f32) -> Self {
        Self {
            start_sample,
            duration_samples,
            from_db,
            to_db,
        }
    }
}
