# MediaCogs

MediaCogs is a Rust 2024 library for local image, text, audio and video processing. Build a request, then pass it to `execute` on the appropriate processor. Inputs are borrowed until the call completes.

| Feature | What it enables |
| --- | --- |
| No default features | Native PNG, JPEG and WebP processing, text shaping and composition. No executable or network dependency. |
| `ffmpeg` (default) | Audio and video via local FFmpeg and ffprobe executables. |
| `downloads` | Explicit installation of a pinned FFmpeg pair. Independent of tool discovery. |
| `testing` | Typed, ordered mock calls and fixture publication. |

## Images and text

Run `cargo run --no-default-features --example title` for a mixed Hindi and English title. The stateless `ImageProcessor` reads local paths or encoded bytes. PNG is the default output. Choose JPEG with an explicit quality or lossless WebP using `with_encoding`.

```rust
use mediacogs::{Anchor, Fit, ImageProcessor, ImageThumbnail, Layer, RenderImage, RenderText, TextBox};

async fn cover(photo: &[u8]) -> Result<Vec<u8>, mediacogs::MediaError> {
    let images = ImageProcessor::new();
    let mut title = Vec::new();
    let layout = TextBox::tight().with_font_size(48).with_padding(24, 14);
    images.execute(RenderText::new(layout, "नई दिल्ली • New Delhi", &mut title)).await?;

    let mut poster = Vec::new();
    images.execute(
        RenderImage::new(photo, &mut poster)
            .with_fit(Fit::cover(1280, 720))
            .with_layer(Layer::image(&title).at(Anchor::BottomLeft).offset(24, -24)),
    ).await?;

    let mut preview = Vec::new();
    images.execute(ImageThumbnail::new(&poster, &mut preview, 320, 180)).await?;
    Ok(preview)
}
```

- `RenderImage::with_crop` selects encoded pixels before fitting. Contain preserves the entire source and pads the canvas. Cover crops centrally. Thumbnails fit within both bounds without padding or upscaling.
- `TextBox::tight` follows visible ink including glyph overhang, outlines, shadows and padding. `wrapped(width)` grows vertically. `fixed(width, height)` controls both axes. Choose overflow error, shrinking or clipping. Alignment positions text inside the layout. An anchor places the layer on the parent canvas.
- Choose bundled Latin and Devanagari faces, `Font::file(&path)` or `Font::bytes(bytes)`. Omitted style and weight follow the selected face. Missing glyphs and unsupported selections fail explicitly. Font data is limited to 32 MiB and text to 64 KiB.
- For a background, use `MeasureText` to get the canvas, then `RenderImage::blank` with a color, gradient or image followed by `Layer::text`. Still canvases and text boxes allow up to 8192 pixels per axis within the allocation budget. Thumbnails and video are limited to 4096.
- Layers paint in insertion order. Signed offsets move right and down from the chosen anchor. Use a width, fit box or parent framing. Sizing precedes transforms. Normal, multiply, screen, overlay and add operate on nonlinear SDR RGB with opacity applied to source alpha. Transparent destinations retain the source color. Stills reject moving layers, timing and fades.

## Video timeline

Install FFmpeg and ffprobe on PATH or set both paths with `MediaProcessorOptions::with_tools`. Create one processor at startup. It resolves the pair, verifies capabilities and launches tools per operation. Local inputs must be seekable files. This processor also supports image rendering with FFmpeg-assisted lossless JPEG normalization.

```rust,no_run
# #[cfg(feature = "ffmpeg")]
# async fn compose(photo: &[u8], movie: &std::path::Path, score: &std::path::Path, output: &std::path::Path) -> Result<(), mediacogs::MediaError> {
use mediacogs::{AudioMix, AudioClip, AudioTime, Canvas, Clip, Effect, Layer, MediaProcessorOptions,
    Rect, RenderVideo, TextBox, Transition};

let media = MediaProcessorOptions::default().create().await?;
let opening = Clip::image(photo, 96).with_pan_zoom(
    Rect::new(0, 0, 1920, 1080),
    Rect::new(320, 180, 1280, 720),
);
media.execute(
    RenderVideo::new([opening, Clip::video(movie)], output)
        .with_canvas(Canvas::exact(1280, 720))
        .with_fps(24)
        .with_transition_after(0, Transition::dissolve(12))
        .with_layer(Layer::text(TextBox::tight(), "Delhi").during(0..72))
        .with_audio_mix(&AudioMix::new([AudioClip::new(score).with_trim(AudioTime::Samples(0)..AudioTime::Samples(96_000))]))
        .with_effect(Effect::FadeOut { frames: 8 }),
).await?;
# Ok(())
# }
```

A path alone represents video. `Clip::image` holds an image for a positive frame count, including a single frame. Pan and zoom interpolate between in-bounds crops matching the output aspect. The first picture or initial crop determines the default dimensions. An explicit video canvas must have even dimensions.

The default clock is 24 fps with decoded timing and contain framing. `ClipTiming::Duration` rounds reported durations and allows one trailing frame of padding per video. Dissolves consume their overlap once. The playback cap applies after transitions and effects apply to the finished picture.

`Layer::during(start..end)` selects a nonempty half-open range of final output frames. Moving layers begin at their source offset in output-cadence frames, can span cuts and contribute picture only. A short source fails. The underlying picture continues to play. Moving layers reject shear. Layered video rejects tagged PQ and HLG.

Embedded audio follows the picture, with silence for missing tracks and crossfades through dissolves. Use `VideoAudio::Silent` or `VideoAudio::Replace` to override it. A standalone replacement retains its AAC-compatible sample rate and layout. Independent placements select the 48 kHz stereo mixer. Placement bounds, looping, gain ramps and fades use samples. Absolute frame boundaries round to samples to avoid cumulative drift.

## One soundtrack for audio and video

```rust,no_run
# #[cfg(feature = "ffmpeg")]
# async fn mix(media: &mediacogs::MediaProcessor, voice: &std::path::Path, score: &std::path::Path, footage: &std::path::Path, wav: &std::path::Path, mp4: &std::path::Path) -> Result<(), mediacogs::MediaError> {
use mediacogs::{AudioClip, AudioEffect, AudioMix, AudioTransition, Clip, RenderAudio,
    RenderVideo, VideoAudio};
use std::time::Duration;
let ms = Duration::from_millis;
let mix = AudioMix::new([
    AudioClip::new(voice).with_trim(ms(0)..ms(2000)),
    AudioClip::new(voice).with_trim(ms(2500)..ms(4600)),
])
.with_transition_after(0, AudioTransition::crossfade(ms(100)))
.with_clip_at(ms(500), AudioClip::new(score)
    .with_max_duration(ms(3500)).with_gain_db(-16.).with_fade_out(ms(200)))
.with_effect(AudioEffect::Limiter { peak_db: -1. });
media.execute(RenderAudio::new(&mix, wav)).await?;
media.execute(RenderVideo::new([Clip::video(footage).with_trim(0..96)], mp4)
    .with_audio(VideoAudio::Silent).with_audio_mix(&mix)).await?;
# Ok(())
# }
```

The voice edits play sequentially with 100 ms of shared time. The score starts half a second into the result. The mix lasts four seconds. Both renders borrow the same plan and can run independently. The video call mixes during the final encode. It rejects a mix extending beyond the picture and pads shorter sound with silence.

- Use `Duration` or `AudioTime::Samples(n)` at 48 kHz. Boundaries round to the nearest sample with ties up. A trim requires the complete interval. A cap permits earlier EOF. For a capped, untrimmed source without loops, any required length probe stops at the cap. A prefix loop repeats a verified period before trim. A selected or seamless loop repeats the selection for a finite duration. Seamless cycles begin after the head overlap, with the tail crossfaded into that head.
- Apply effects in insertion order to each sound before gain, millisecond-evaluated gain ramps and fades. Tempo is clip-only. Pitch compensates duration. Echo and convolution tails stop at the clip boundary. Reverb takes a local impulse up to ten seconds. Linear and equal-power crossfades consume their overlap once. Use ramps for manual ducking.
- Mix effects act on the independent sounds. Embedded or replacement audio joins at the final peak limiter. Normalize uses FFmpeg's single-pass dynamic loudness target before subsequent processing. A silent or too-short signal with no gated measurement fails. Use `MeasureLoudness` on the result for delivery decisions.
- Up to 256 sources, 32 effects per chain and 128 ordered ramps per clip. Buffered selections are limited to 120 seconds. The default export is stereo PCM24 WAV. MP3 takes an explicit bitrate in kbps.

**Updating callers.** Replace `MixTrack` and `AudioPlacement` with `AudioClip`. Pass the old output start to `AudioMix::default().with_clip_at(start, clip)` for parallel tracks. Use `AudioMix::new` for concatenation. Replace `MixAudio` with `RenderAudio::new(&mix, output)` and movie placements with `with_audio_mix(&mix)`. Prefer the clip constructors over variant literals. The clip fields changed, `Effect` now borrows LUT paths and the ordered effects list stores an optional region with each effect.

## Playback, layers and export

- `Clip::video(path).with_trim(24..144).with_playback(Playback::Fit { frames: 96 })` selects 120 output-cadence frames and retimes them to 96. Speed and fit preserve pitch. Freeze inserts silence. Reverse, repeat, seamless and ping-pong buffer up to 32 megapixels and 120 seconds per selection. Ping-pong skips duplicate turn frames. When a cycle spans a fractional number of samples, embedded audio is continuously resampled to the picture clock. Pan and zoom also work on moving clips.
- A transition between adjacent clips uses one overlap, including for embedded audio. Choose dissolve, fade through a color, wipe, slide or push. Slide moves the incoming picture over a stationary one. Push moves both. Apply ordered final color, fade, blur, pixelation and Cube LUT effects with `with_effect` or `with_effect_in` for a canvas rectangle.
- `Layer::with_mask` multiplies alpha by a fitted alpha or luminance channel or by chroma-key coverage. Video masks need enough frames and supply no audio. `Motion` adds offset and clockwise rotation, and multiplies scale and opacity. Use endpoints or up to 32 ordered local frame keys per property. An interval of one frame samples the start. Animated geometry and moving masks require normal blending. Moving sources and masks reject shear. Motion keys, cue ranges and mask sources are validated even on invisible layers.
- `Layer::subtitles(style, &cues)` burns in ordered, disjoint layer-local frame ranges. Highlight byte spans must respect shaped clusters and use cue-local frames. Use separate layers for simultaneous speakers. Use `SubtitleFormat` for plain SRT and WebVTT and `TimedCue::at_fps` to round timestamps up. For selectable subtitles pass a lowercase three-letter language tag and timed cues to `with_subtitle_track`. Motion and clipping apply to the common bounds of the rendered cues. One burn-in track uses a single image input with at most 4,096 changes and 512 MiB of staged rasters.
- The default is H.264 MP4. Choose an explicit `VideoEncoding` for HEVC, VP9, ProRes, GIF, animated WebP or a numbered PNG directory. Choose silent audio for image exports. GIF needs whole centiseconds of at least 20 ms per frame and WebP needs whole milliseconds. Encoder and decoder availability varies by build. Transparent VP9 and ProRes, WebP and PNG sequences require straight cuts, normal blending and no final effects. Contain fitting keeps unused space transparent on these profiles. Tagged VP9 alpha inputs use the libvpx-vp9 decoder when transparency is needed. WebM audio can also be reused independently. An unavailable profile fails without substituting another format.
- `ExtractFrames` and PNG export stage all numbered files starting at `000000.png`, verify the count and geometry, then exclusively rename the directory on macOS or Linux. The destination must be absent. Other platforms fail explicitly. The limit is 4,096 files and 512 megapixels in total.


## Inspection and editing

| Request | Result |
| --- | --- |
| `ProbeMedia`, `ValidateMedia` | Read stream metadata or decode against a profile. The native image processor supports image and PNG profiles. |
| `AudioDuration`, `CountAudioSamples` | Get a positive duration by the selected basis or count decoded samples at the requested rate. |
| `MeasurePictureTiming` | Read the displayed picture span and average interval. |
| `DetectAudibleSpan` | Find a sustained range or report no sustained audio or a recording beyond the requested limit. |
| `RenderAudio` with `AudioMix` | Render a shared mix to WAV or MP3. |
| `VideoThumbnail` | Fit the displayed frame into a bounding box. The default is the first picture. A timestamp is relative to that picture and excludes the end. |
| `ExtractLastFrame` | Decode through EOF and publish the final displayed frame as RGB PNG. |
| `TrimVideo` | Retain a time-capped prefix with optional fit and primary audio. |
| `TrimVideoFrames` | Normalize cadence, optionally restrict accepted source sizes and pad, then verify the exact silent frame count. |
| `CopyVideoStream` | Copy the picture to MP4 and remove or replace audio. Pad a short replacement and reject overruns greater than one microsecond. |
| `ExtractFrames`, `ContactSheet` | Extract sorted normalized indices or sample a grid across decoded frames. The grid includes both endpoints, repeating cells for short footage. One cell uses frame zero. |
| `CompareFrames` | Native mean absolute RGBA differences in 0–255 units for equally sized images. |
| `DetectSceneChanges`, `DetectBlackFrames`, `DetectFrozenFrames`, `MeasureMotion` | Thresholds and scores in 0–1 units on 32×18 luma thumbnails, up to 65,536 frames. Candidate cuts use mean absolute change. A stationary shot can qualify as frozen. |
| `DetectSilence`, `AudioWaveform` | Stereo dBFS silence intervals and min/max bins at 48 kHz, up to five minutes of PCM. Intervals include qualifying trailing runs and exclude the end sample. |
| `MeasureLoudness` | Integrated LUFS and true peak in dBTP, with undefined values represented by `None`. |

## Package downloads

With `downloads`, call `downloads::install(downloads::Package::Ffmpeg, directory).await?` explicitly. Pass the returned directory's `ffmpeg` and `ffprobe` paths to `with_tools`. Apple Silicon macOS uses Shaka binaries and GNU/Linux x86-64 uses Jellyfin's portable archive. See the [manifest](src/downloads/catalog.rs) for versions, sources and SHA-256 pins. Review the upstream distribution licenses before redistributing binaries. No binaries are bundled.

Downloads use bounded HTTPS transfers and restricted redirect hosts. Verified files are published together in a versioned subdirectory. Existing installations are checked before reuse. Damaged and incomplete installations are preserved and reported.

## Failures and testing

Outputs use a new file or a mutable byte buffer. A verified file is linked into place without overwriting an existing destination. A buffer changes only after successful encoding and verification. Inspect `MediaError::operation`, `local_media` and the cause chain for stage, input index, tool termination and cleanup evidence. A cleanup failure after publication identifies the committed output. Treat explicit stderr excerpts as private.

Inject `ExecuteLocal<R>` to test callers. With `testing` enabled, use `MediaMock::builder().media(Media::render_image(fixture)).build()?` and check `verify()` at the end. Clones share progress. Predicates must be pure and may run more than once. Keep labels free of secrets. An application-owned adapter can inspect `MediaStep::into_parts` and `ScriptedRequest::inspect`, then await `ScriptedRequest::apply` before advancing its plan. See [mock examples](tests/media_mock.rs).

Run `cargo test --no-default-features` for native tests, `cargo test --all-features` for offline checks, and `cargo test --features testing -- --include-ignored` for local FFmpeg coverage. Running all features with ignored tests also downloads and verifies real releases in temporary directories.

Code is licensed under MIT or Apache-2.0. The bundled fonts have separate [font notices](assets/fonts/README.md).
