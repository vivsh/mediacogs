use super::*;

struct Prefix(&'static [u8]);
impl Runner for Prefix {
    async fn run(
        &self,
        _: &'static str,
        stage: LocalStage,
        tool: Tool,
        cmd: Command,
        limit: usize,
    ) -> Result<Vec<u8>, MediaError> {
        assert_eq!((stage, tool), (LocalStage::Validation, Tool::Ffmpeg));
        assert!(limit <= 16384);
        let args: Vec<_> = cmd.get_args().map(|a| a.to_str().unwrap()).collect();
        assert!(
            args.windows(2)
                .any(|a| a == ["-protocol_whitelist", "file"])
        );
        assert!(
            args.windows(2)
                .any(|a| a[0] == "-format_whitelist" && a[1].split(',').any(|x| x == "webm"))
        );
        assert!(args.windows(2).any(|a| a[0] == "-af"
            && a[1].starts_with(SOURCE_FORMAT)
            && a[1].contains("atrim=end_sample=4800,")));
        Ok(self.0.to_vec())
    }
}

#[tokio::test]
async fn capped_probe_stops_at_limit_and_requires_final_evidence() {
    let clip = AudioClip::new(Path::new("long.webm"))
        .with_max_duration(AudioTime::Samples(4800))
        .with_fade_in(AudioTime::Samples(10));
    let mut graph = String::new();
    let measured = selection(
        &Prefix(b"out_time_us=50000\nprogress=end\n"),
        &clip,
        0,
        OP,
        false,
        &mut graph,
    )
    .await
    .unwrap();
    assert_eq!(measured, Some(2400));
    assert_eq!(graph, ",atrim=end_sample=4800,asetpts=PTS-STARTPTS");
    for bad in [
        b"out_time_us=200000\nprogress=end\n".as_slice(),
        b"out_time_us=50000\nprogress=continue\nprogress=end\n",
        b"out_time_us=1\nprogress=end\n",
    ] {
        let err = selection(&Prefix(bad), &clip, 0, OP, true, &mut graph)
            .await
            .unwrap_err();
        assert_eq!(err.local_media().unwrap().issue, LocalIssue::MalformedProbe);
    }
}
