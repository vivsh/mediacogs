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
use mediacogs::{AudioPlacement, Canvas, Clip, Effect, Layer, MediaProcessorOptions,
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
        .with_audio_placement(AudioPlacement::new(score, 0..96_000, 0))
        .with_effect(Effect::FadeOut { frames: 8 }),
).await?;
# Ok(())
# }
```

A path alone represents video. `Clip::image` holds an image for a positive frame count, including a single frame. Pan and zoom interpolate between in-bounds crops matching the output aspect. The first picture or initial crop determines the default dimensions. An explicit video canvas must have even dimensions.

The default clock is 24 fps with decoded timing and contain framing. `ClipTiming::Duration` rounds reported durations and allows one trailing frame of padding per video. Dissolves consume their overlap once. The playback cap applies after transitions and effects apply to the finished picture.

`Layer::during(start..end)` selects a nonempty half-open range of final output frames. Moving layers begin at their source offset in output-cadence frames, can span cuts and contribute picture only. A short source fails. The underlying picture continues to play. Moving layers reject shear. Layered video rejects tagged PQ and HLG.

Embedded audio follows the picture, with silence for missing tracks and crossfades through dissolves. Use `VideoAudio::Silent` or `VideoAudio::Replace` to override it. A standalone replacement retains its AAC-compatible sample rate and layout. Independent placements select the 48 kHz stereo mixer. Placement bounds, looping, gain ramps and fades use samples. Absolute frame boundaries round to samples to avoid cumulative drift.

## Inspection and editing

| Request | Result |
| --- | --- |
| `ProbeMedia`, `ValidateMedia` | Read stream metadata or decode against a profile. The native image processor supports image and PNG profiles. |
| `AudioDuration`, `CountAudioSamples` | Get a positive duration by the selected basis or count decoded samples at the requested rate. |
| `MeasurePictureTiming` | Read the displayed picture span and average interval. |
| `DetectAudibleSpan` | Find a sustained range or report no sustained audio or a recording beyond the requested limit. |
| `MixAudio` with `MixTrack` | Render peak-limited 48 kHz stereo PCM24 WAV with millisecond starts, gain and optional sample caps. |
| `VideoThumbnail` | Fit the displayed frame into a bounding box. The default is the first picture. A timestamp is relative to that picture and excludes the end. |
| `ExtractLastFrame` | Decode through EOF and publish the final displayed frame as RGB PNG. |
| `TrimVideo` | Retain a time-capped prefix with optional fit and primary audio. |
| `TrimVideoFrames` | Normalize cadence, optionally restrict accepted source sizes and pad, then verify the exact silent frame count. |
| `CopyVideoStream` | Copy the picture to MP4 and remove or replace audio. Pad a short replacement and reject overruns greater than one microsecond. |

## Package downloads

With `downloads`, call `downloads::install(downloads::Package::Ffmpeg, directory).await?` explicitly. Pass the returned directory's `ffmpeg` and `ffprobe` paths to `with_tools`. Apple Silicon macOS uses Shaka binaries and GNU/Linux x86-64 uses Jellyfin's portable archive. See the [manifest](src/downloads/catalog.rs) for versions, sources and SHA-256 pins. Review the upstream distribution licenses before redistributing binaries. No binaries are bundled.

Downloads use bounded HTTPS transfers and restricted redirect hosts. Verified files are published together in a versioned subdirectory. Existing installations are checked before reuse. Damaged and incomplete installations are preserved and reported.

## Failures and testing

Outputs use a new file or a mutable byte buffer. A verified file is linked into place without overwriting an existing destination. A buffer changes only after successful encoding and verification. Inspect `MediaError::operation`, `local_media` and the cause chain for stage, input index, tool termination and cleanup evidence. A cleanup failure after publication identifies the committed output. Treat explicit stderr excerpts as private.

Inject `ExecuteLocal<R>` to test callers. With `testing` enabled, use `MediaMock::builder().media(Media::render_image(fixture)).build()?` and check `verify()` at the end. Clones share progress. Predicates must be pure and may run more than once. Keep labels free of secrets. An application-owned adapter can inspect `MediaStep::into_parts` and `ScriptedRequest::inspect`, then await `ScriptedRequest::apply` before advancing its plan. See [mock examples](tests/media_mock.rs).

Run `cargo test --no-default-features` for native tests, `cargo test --all-features` for offline checks, and `cargo test --features testing -- --include-ignored` for local FFmpeg coverage. Running all features with ignored tests also downloads and verifies real releases in temporary directories.

Code is licensed under MIT or Apache-2.0. The bundled fonts have separate [font notices](assets/fonts/README.md).
