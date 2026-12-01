//! Behaviour: a smoothstep crop key stays frame-identical across cuts.

mod common;

use common::*;

#[test]
fn a_smoothstep_split_matches_the_uncut_render_at_24_and_30_fps() {
    for fps in [24u32, 30] {
        let s = Sandbox::new();
        let media = format!("ramp_smooth_{fps}.mp4");
        testsrc_ramp(&s, &media, fps);
        s.ok(&["init", "--force"]);
        let mut project: serde_json::Value =
            serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
        project["sequences"][0]["fps"] = serde_json::json!(format!("{fps}/1"));
        s.write(P, &serde_json::to_string_pretty(&project).unwrap());
        s.ok(&["import", media.as_str()]);
        s.ok(&["add", media.as_str(), "--in", "0", "--out", "2.2"]);
        s.ok(&["effect", "crop", "--clip", "1", "--x", "0", "--w", "50"]);
        s.ok(&[
            "effect",
            "crop",
            "--clip",
            "1",
            "--at",
            "2",
            "--x",
            "42.5",
            "--w",
            "50",
            "--ease",
            "smoothstep",
        ]);

        let whole = format!("whole_smooth_{fps}.mp4");
        let split = format!("split_smooth_{fps}.mp4");
        s.ok(&["export", "-o", &whole, "--crf", "0"]);
        // Two arbitrary cuts: the second one must not resample the head the
        // first one already rebased.
        s.ok(&["split", "--at", "0.8"]);
        s.ok(&["split", "--at", "1.6"]);
        let project: serde_json::Value =
            serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
        let segments = project["sequences"][0]["timeline"]["tracks"][0]["segments"]
            .as_array()
            .unwrap();
        assert_eq!(segments.len(), 3, "two splits produce three clips");

        s.ok(&["export", "-o", &split, "--crf", "0"]);
        let frames = s.frame_count(&whole);
        assert_eq!(
            s.frame_count(&split),
            frames,
            "splits must not grow the export"
        );
        for frame in 0..frames {
            let psnr = frame_psnr(&s, &whole, &split, frame);
            assert!(
                psnr >= 60.0,
                "{fps} fps frame {frame}: a smoothstep cut moved the window \
                 ({psnr:.2} dB)"
            );
        }
    }
}
