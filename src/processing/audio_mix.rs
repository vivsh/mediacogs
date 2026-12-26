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
/// Expresses an exact boundary on the 48 kHz clock.
pub const fn samples(n: u64) -> AudioTime {
    AudioTime::Samples(n)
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
    pub(super) input: &'a Path,
    /// Exact selection, ending before the given boundary.
    pub(super) trim: Option<Range<AudioTime>>,
    /// Optional loop instruction.
    pub(super) repeat: Option<AudioLoop>,
    /// Upper bound that accepts an earlier end of file.
    pub(super) limit: Option<AudioTime>,
    /// Initial gain in dB.
    pub(super) gain_db: f32,
    /// Local entry fade.
    pub(super) fade_in: AudioTime,
    /// Local exit fade.
    pub(super) fade_out: AudioTime,
    /// Ordered automation relative to playback start.
    pub(super) ramps: Vec<GainRamp>,
    /// Filters before gain and fades.
    pub(super) effects: Vec<AudioEffect<'a>>,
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
    /// Returns the source path.
    pub fn input(&self) -> &'a Path {
        self.input
    }
    /// Returns the exact source selection.
    pub fn get_trim(&self) -> Option<&Range<AudioTime>> {
        self.trim.as_ref()
    }
    /// Returns the repetition policy.
    pub fn repeat(&self) -> Option<AudioLoop> {
        self.repeat
    }
    /// Returns the duration cap.
    pub fn get_limit(&self) -> Option<AudioTime> {
        self.limit
    }
    /// Returns the initial gain in dB.
    pub fn get_gain_db(&self) -> f32 {
        self.gain_db
    }
    /// Returns the entry fade.
    pub fn get_fade_in(&self) -> AudioTime {
        self.fade_in
    }
    /// Returns the exit fade.
    pub fn get_fade_out(&self) -> AudioTime {
        self.fade_out
    }
    /// Returns the gain ramps.
    pub fn ramps(&self) -> &[GainRamp] {
        &self.ramps
    }
    /// Returns the ordered effects.
    pub fn effects(&self) -> &[AudioEffect<'a>] {
        &self.effects
    }

    /// Select the whole local recording at unity gain.
    pub fn new(input: &'a (impl AsRef<Path> + ?Sized)) -> Self {
        Self {
            input: input.as_ref(),
            trim: None,
            repeat: None,
            limit: None,
            gain_db: 0.,
            fade_in: AudioTime::Samples(0),
            fade_out: AudioTime::Samples(0),
            ramps: vec![],
            effects: vec![],
        }
    }
    /// Require this exact half-open selection.
    pub fn trim<T: Into<AudioTime>>(mut self, range: Range<T>) -> Self {
        self.trim = Some(range.start.into()..range.end.into());
        self
    }
    /// Cap the selected audio, accepting an earlier EOF.
    #[must_use]
    pub fn limit(mut self, d: impl Into<AudioTime>) -> Self {
        self.limit = Some(d.into());
        self
    }
    /// Repeat a verified prefix before applying the required trim.
    #[must_use]
    pub fn repeat_prefix(mut self, d: impl Into<AudioTime>) -> Self {
        self.repeat = Some(AudioLoop::First(d.into()));
        self
    }
    /// Repeat the selection for a finite duration.
    #[must_use]
    pub fn loop_for(mut self, d: impl Into<AudioTime>) -> Self {
        self.repeat = Some(AudioLoop::Selected(d.into()));
        self
    }
    /// Repeat the selected audio with a linear overlap.
    pub fn seamless_loop(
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
    #[must_use]
    pub fn gain_db(mut self, db: f32) -> Self {
        self.gain_db = db;
        self
    }
    /// Fade from silence.
    #[must_use]
    pub fn fade_in(mut self, d: impl Into<AudioTime>) -> Self {
        self.fade_in = d.into();
        self
    }
    /// Fade to silence.
    #[must_use]
    pub fn fade_out(mut self, d: impl Into<AudioTime>) -> Self {
        self.fade_out = d.into();
        self
    }
    /// Add one ordered gain change.
    #[must_use]
    pub fn gain_ramp(mut self, ramp: GainRamp) -> Self {
        self.ramps.push(ramp);
        self
    }
    /// Append a filter in signal order.
    #[must_use]
    pub fn effect(mut self, fx: AudioEffect<'a>) -> Self {
        self.effects.push(fx);
        self
    }
}
/// Reusable sound instructions. Default starts with no sequential sources.
#[derive(Clone, Debug, Default)]
pub struct AudioMix<'a> {
    pub(super) sequence: Vec<(Option<AudioTransition>, AudioClip<'a>)>,
    pub(super) placements: Vec<(AudioTime, AudioClip<'a>)>,
    pub(super) effects: Vec<AudioEffect<'a>>,
}
impl<'a, C: Into<AudioClip<'a>>> FromIterator<C> for AudioMix<'a> {
    fn from_iter<T: IntoIterator<Item = C>>(clips: T) -> Self {
        Self {
            sequence: clips.into_iter().map(|clip| (None, clip.into())).collect(),
            ..Self::default()
        }
    }
}
impl<'a> AudioMix<'a> {
    /// Starts an empty sequence. Add sequential or positioned sources before rendering.
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends a sequential sound with a straight cut.
    #[must_use]
    pub fn append(mut self, clip: impl Into<AudioClip<'a>>) -> Self {
        self.sequence.push((None, clip.into()));
        self
    }

    /// Appends a sound overlapping the preceding clip. A missing preceding clip fails execution.
    #[must_use]
    pub fn join(mut self, transition: AudioTransition, clip: impl Into<AudioClip<'a>>) -> Self {
        self.sequence.push((Some(transition), clip.into()));
        self
    }

    /// Adds an independent sound on the output clock.
    #[must_use]
    pub fn place(mut self, time: impl Into<AudioTime>, clip: impl Into<AudioClip<'a>>) -> Self {
        self.placements.push((time.into(), clip.into()));
        self
    }

    /// Processes the mix before combining it with embedded movie audio.
    #[must_use]
    pub fn effect(mut self, fx: AudioEffect<'a>) -> Self {
        self.effects.push(fx);
        self
    }

    /// Borrows each incoming join and its clip in sequence order.
    pub fn sequence(&self) -> &[(Option<AudioTransition>, AudioClip<'a>)] {
        &self.sequence
    }
    /// Borrows positioned sounds in insertion order.
    pub fn placements(&self) -> &[(AudioTime, AudioClip<'a>)] {
        &self.placements
    }
    /// Borrows the ordered mix effects.
    pub fn effects(&self) -> &[AudioEffect<'a>] {
        &self.effects
    }

    /// Exports this mix as PCM24 stereo WAV to a new file.
    #[must_use]
    pub fn wav<'r>(&'r self, path: &'r (impl AsRef<Path> + ?Sized)) -> RenderAudio<'r> {
        RenderAudio {
            mix: self,
            output: path.as_ref(),
            encoding: AudioEncoding::WavPcm24,
        }
    }

    /// Exports this mix as stereo MP3. Execution validates the bitrate in kbps.
    #[must_use]
    pub fn mp3<'r>(
        &'r self,
        path: &'r (impl AsRef<Path> + ?Sized),
        bitrate_kbps: u16,
    ) -> RenderAudio<'r> {
        RenderAudio {
            mix: self,
            output: path.as_ref(),
            encoding: AudioEncoding::Mp3 { bitrate_kbps },
        }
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
    pub(super) mix: &'a AudioMix<'a>,
    pub(super) output: &'a Path,
    pub(super) encoding: AudioEncoding,
}
impl<'a> RenderAudio<'a> {
    /// Borrows the shared composition.
    pub fn mix(&self) -> &'a AudioMix<'a> {
        self.mix
    }
    /// Returns the new destination.
    pub fn output(&self) -> &'a Path {
        self.output
    }
    /// Returns the delivery profile.
    pub fn encoding(&self) -> AudioEncoding {
        self.encoding
    }
}
/// Gain change measured from the start of a placement.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct GainRamp {
    pub(super) start: AudioTime,
    pub(super) duration: AudioTime,
    pub(super) from_db: f32,
    pub(super) to_db: f32,
}
impl GainRamp {
    /// Constructs a clip-relative ramp. Zero duration makes a step. Times are checked on execution.
    pub fn new(
        start: impl Into<AudioTime>,
        duration: impl Into<AudioTime>,
        from_db: f32,
        to_db: f32,
    ) -> Self {
        Self {
            start: start.into(),
            duration: duration.into(),
            from_db,
            to_db,
        }
    }
    /// Returns the start on the clip clock.
    pub fn start(&self) -> AudioTime {
        self.start
    }
    /// Returns the requested ramp duration.
    pub fn duration(&self) -> AudioTime {
        self.duration
    }
    /// Returns the initial gain in dB.
    pub fn from_db(&self) -> f32 {
        self.from_db
    }
    /// Returns the final gain in dB.
    pub fn to_db(&self) -> f32 {
        self.to_db
    }
}
