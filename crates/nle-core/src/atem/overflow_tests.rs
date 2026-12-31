use super::*;

fn fps() -> Seconds {
    Seconds::new(30, 1)
}

fn header(master: &str, files: &[(&str, &str, &str)]) -> String {
    let sources: Vec<String> = files
        .iter()
        .enumerate()
        .map(|(i, (name, file, start))| {
            format!(
                r#"{{"_index_":{i},"name":"{name}","file":"{file}","startTimecode":"{start}"}}"#
            )
        })
        .collect();
    format!(
        r#"{{"version":1,"masterTimecode":"{master}","mixEffectBlocks":[{{"source":0,"onAir":true}}],"sources":[{}]}}"#,
        sources.join(",")
    )
}

fn cut(master: &str, source: u32, on_air: bool) -> String {
    format!(
        r#"{{"masterTimecode":"{master}","mixEffectBlocks":[{{"source":{source},"onAir":{on_air}}}]}}"#
    )
}

#[test]
fn source_index_overflow_refuses() {
    let text = [
        header(
            "00:00:00:00",
            &[("Camera 1", "CAM 1 01.mp4", "00:00:00:00")],
        ),
        r#"{"sources":[{"_index_":4294967295,"name":"x"},{"name":"y"}]}"#.to_string(),
    ]
    .join("\n");
    assert!(matches!(
        parse_log(&text, fps()),
        Err(AtemError::SourceIndexOverflow)
    ));
}

#[test]
fn header_compare_at_max_frames_does_not_overflow() {
    let fps = Seconds::new(i64::MAX, 1);
    let text = [
        header(
            "00:00:01:00",
            &[("Camera 1", "CAM 1 01.mp4", "00:00:01:00")],
        ),
        header(
            "00:00:01:00",
            &[("Camera 1", "CAM 1 01.mp4", "00:00:01:00")],
        ),
        cut("00:00:01:00", 0, false),
    ]
    .join("\n");
    let _ = parse_log(&text, fps);
}
