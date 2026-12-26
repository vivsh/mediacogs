use super::*;

struct PictureProbe(&'static str);
impl Runner for PictureProbe {
    async fn run(
        &self,
        _: &'static str,
        stage: Stage,
        tool: Tool,
        cmd: Command,
        _: usize,
    ) -> Result<Vec<u8>, MediaError> {
        assert_eq!((tool, stage), (Tool::Ffprobe, Stage::Probe));
        assert!(
            cmd.get_args()
                .any(|arg| arg.to_string_lossy().contains("stream_tags=alpha_mode"))
        );
        Ok(format!(r#"{{"streams":[{{"codec_name":"vp9","width":32,"height":16,"pix_fmt":"yuv420p","tags":{}}}]}}"#, self.0).into_bytes())
    }
}

#[tokio::test]
async fn decoder_override_is_scoped_to_tagged_vp9() {
    for (tags, alpha) in [
        (r#"{"ALPHA_MODE":"1"}"#, true),
        (r#"{"alpha_mode":"0"}"#, false),
        ("{}", false),
    ] {
        let picture = picture(&PictureProbe(tags), "render_video", Path::new("card.webm"))
            .await
            .unwrap();
        let mut cmd = Command::new("ffmpeg");
        picture.configure_decoder(&mut cmd);
        assert_eq!(cmd.get_args().any(|arg| arg == "libvpx-vp9"), alpha);
    }
}

#[tokio::test]
async fn subtitles_stage_at_text_size_on_a_4k_canvas() {
    use crate::{subtitle::Cue, text::TextBox};
    let d = tempfile::tempdir().unwrap();
    let cues = [Cue::new(1..2, "Hi"), Cue::new(2..5, "Longer")];
    let layer = Layer::subtitles(&cues, TextBox::tight().font_size(24));
    let canvas = (3840, 2160);
    super::validate_structure(std::slice::from_ref(&layer), None, "render_video").unwrap();
    validate_layer(&layer, 6, canvas, 0, "render_video").unwrap();
    let (_, _, (w, h)) =
        crate::processing::subtitles::stage(&layer, &d.path().join("out"), 0, canvas, 6, 24)
            .await
            .unwrap();
    assert!(w < 150 && h < 60);
    for n in 0..5 {
        assert_eq!(
            image::image_dimensions(d.path().join(format!("track0/{n:04}.png"))).unwrap(),
            (w, h)
        );
    }
}
