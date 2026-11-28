//! The bundled pixel and audio tasks.

use super::*;

    #[test]
    fn mean_luma_is_integer_and_order_preserving() {
        // One black frame and one white frame at 1×1.
        let rgb = [0, 0, 0, 255, 255, 255];
        let luma = mean_luma(&rgb, 1, 1, 2).unwrap();
        assert_eq!(luma, [0, 255_000]);

        // A pure red pixel: Rec. 709 luma is 0.2126 × 255 ≈ 54.2.
        let luma = mean_luma(&[255, 0, 0], 1, 1, 1).unwrap();
        assert_eq!(luma, [54_213]);

        let error = mean_luma(&[0, 0, 0], 2, 1, 1).unwrap_err();
        assert!(matches!(error, SidecarError::CorruptInput(_)));
    }

    #[test]
    fn the_bundled_subject_task_finds_a_coloured_box() {
        // 4×2 frame: a red 2×1 run at (1,0).
        let rgb = [
            0, 0, 0, 255, 0, 0, 255, 0, 0, 0, 0, 0, // row 0
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, // row 1
        ];
        let frames = detect_subject_boxes(&rgb, 4, 2, 1, &["red".to_string()], 0).expect("detect");
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].index, 0);
        assert_eq!(frames[0].boxes.len(), 1);
        assert_eq!(
            frames[0].boxes[0].rect,
            BoxRect {
                x: 250_000,
                y: 0,
                w: 500_000,
                h: 500_000,
            }
        );
        assert_eq!(frames[0].boxes[0].confidence_milli, 1000);
        assert_eq!(frames[0].boxes[0].subject.label, "red");
        assert!(frames[0].boxes[0].subject.id.is_none());

        // A label with no matching pixels is an empty frame, not an error.
        let frames = detect_subject_boxes(&rgb, 4, 2, 1, &["blue".to_string()], 0).expect("detect");
        assert!(frames[0].boxes.is_empty());

        // The bundled detector is a test double, not an arbitrary classifier.
        let error = detect_subject_boxes(&rgb, 4, 2, 1, &["face".to_string()], 0).unwrap_err();
        assert!(matches!(error, SidecarError::Unsupported(_)), "{error:?}");
        // Labels are exact lowercase class names: no silent case folding that
        // the check (an exact comparison) could not match later.
        let error = detect_subject_boxes(&rgb, 4, 2, 1, &["RED".to_string()], 0).unwrap_err();
        assert!(matches!(error, SidecarError::Unsupported(_)), "{error:?}");
    }

    #[test]
    fn audio_levels_use_millionths_of_full_scale() {
        let pcm = |values: &[i16]| {
            values
                .iter()
                .flat_map(|value| value.to_le_bytes())
                .collect::<Vec<u8>>()
        };

        // ±16384 is half scale, so both RMS and peak are 500_000.
        let half = pcm(&[16384, -16384, 16384, -16384]);
        assert_eq!(audio_level(&half), (500_000, 500_000));

        // A full-scale square wave: peak is exactly 1_000_000 and RMS is just
        // under it (the two magnitudes differ by one).
        let full = pcm(&[32767, -32768]);
        let (rms, peak) = audio_level(&full);
        assert_eq!(peak, 1_000_000);
        assert!((999_000..=1_000_000).contains(&rms), "{rms}");

        assert_eq!(audio_level(&pcm(&[0; 8])), (0, 0), "silence");
    }

    #[test]
    fn audio_windows_tile_the_payload_with_a_partial_last_window() {
        let pcm = |values: &[i16]| {
            values
                .iter()
                .flat_map(|value| value.to_le_bytes())
                .collect::<Vec<u8>>()
        };
        let windows = audio_windows(&pcm(&[100, 200, 300, 400, 500]), 1, 5, 2).unwrap();
        let shape: Vec<(u64, u64)> = windows
            .iter()
            .map(|window| (window.start, window.samples))
            .collect();
        assert_eq!(shape, [(0, 2), (2, 2), (4, 1)]);

        // Stereo counts frames, not interleaved values: three frames windowed
        // by two are one full window plus one partial.
        let stereo = pcm(&[100, 100, 200, 200, 300, 300]);
        let windows = audio_windows(&stereo, 2, 3, 2).unwrap();
        let shape: Vec<(u64, u64)> = windows
            .iter()
            .map(|window| (window.start, window.samples))
            .collect();
        assert_eq!(shape, [(0, 2), (2, 1)]);

        // A payload that disagrees with its declared shape is corrupt input.
        let error = audio_windows(&stereo, 2, 4, 2).unwrap_err();
        assert!(matches!(error, SidecarError::CorruptInput(_)), "{error:?}");
    }

