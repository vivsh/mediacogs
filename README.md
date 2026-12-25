# MediaCogs

An unpublished standalone composition pilot for Rust 2024. Run `cargo run --example title --no-default-features` to render a mixed Hindi and English title entirely in memory. The [example](examples/title.rs) uses no external tools.

- `ImageProcessor` borrows paths and buffers for `MeasureText`, `RenderText` and `RenderImage`. PNG is the default. JPEG and WebP are also available. Files must be new and a destination buffer changes only after a successful render. Fonts can come from bundled assets, files or borrowed bytes.
- The default `ffmpeg` feature adds `MediaProcessorOptions::default().create().await`. Install FFmpeg and ffprobe on PATH or use `with_tools` for explicit executables. `RenderVideo` accepts still and moving clips. Timed layers use half-open output frame intervals. A video layer contributes no audio.
- Enable `testing` for `MediaMock::builder().media(Media::render_image(fixture)).build()?` in the `testing` module. Each standalone script owns its progress. Clones share that progress. Check `verify()` after the workflow. Borrowed predicates must be pure and may run more than once. Keep descriptions free of secrets.

An external executor can consume `MediaStep::into_parts`, use `ScriptedRequest::inspect` while matching, then await `ScriptedRequest::apply` before advancing its plan. A missing reply represents expected cancellation. See the [tests](tests/pilot.rs) for publication and cancellation examples.

Run `cargo test --no-default-features` for native rendering and `cargo test --all-features -- --include-ignored` with the tool pair installed. Standalone audio operations, other utility requests and binary installation remain outside this pilot.

The code is licensed under MIT or Apache-2.0. See the [font notices](assets/fonts/README.md) for the bundled Noto fonts.
