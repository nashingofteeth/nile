use nle_core::{Project, Seconds, Transcript, Word};
use nle_protocol::MediaList;

use super::*;
use crate::model::{
    AssetInventory, AudioHealth, Inventory, MicInventory, PartInventory, ShootInventory, SyncNote,
};

struct FakeNile {
    levels: Vec<crate::nile::AudioLevel>,
    calls: Vec<(u32, Seconds, Seconds, Seconds)>,
}

impl CourseNile for FakeNile {
    fn revision(&self) -> u64 {
        0
    }

    fn project(&mut self) -> Result<Project, CourseError> {
        Err(CourseError::Invalid("unused".into()))
    }

    fn media(&mut self) -> Result<MediaList, CourseError> {
        Err(CourseError::Invalid("unused".into()))
    }

    fn add_transcript(&mut self, _: u32, _: Vec<Word>) -> Result<String, CourseError> {
        Err(CourseError::Invalid("unused".into()))
    }

    fn transcripts(&mut self) -> Result<Vec<nle_core::analysis::TranscriptSummary>, CourseError> {
        Err(CourseError::Invalid("unused".into()))
    }

    fn transcript(&mut self, _: &str) -> Result<Transcript, CourseError> {
        Err(CourseError::Invalid("unused".into()))
    }

    fn audio_health(
        &mut self,
        _: u32,
        _: Seconds,
        _: Seconds,
    ) -> Result<Option<AudioHealth>, CourseError> {
        Err(CourseError::Invalid("unused".into()))
    }

    fn audio_levels(
        &mut self,
        asset: u32,
        start: Seconds,
        duration: Seconds,
        window: Seconds,
    ) -> Result<Option<Vec<crate::nile::AudioLevel>>, CourseError> {
        self.calls.push((asset, start, duration, window));
        Ok(Some(self.levels.clone()))
    }
}

fn inventory(file_start: f64) -> Inventory {
    let duration = Seconds::from_integer(20);
    let asset = AssetInventory {
        id: 7,
        path: "/media/mic.wav".into(),
        duration: Some(Seconds::from_integer(150)),
        width: None,
        height: None,
        fps: None,
        audio: true,
        sample_rate: Some(16_000),
        channels: Some(1),
    };
    let part = PartInventory {
        asset: 7,
        path: asset.path.clone(),
        group_start: Seconds::from_integer(100),
        file_start: Seconds::new((file_start * 1000.0) as i64, 1000),
        duration,
        asset_info: asset,
        liveness: None,
    };
    Inventory {
        revision: 1,
        fps: None,
        shoots: vec![ShootInventory {
            shoot: "s1".into(),
            cameras: Vec::new(),
            mics: vec![MicInventory {
                group: "s1/MIC 1".into(),
                number: 1,
                parts: vec![part],
                duration,
                health: AudioHealth::classify(0, 0, 0, 0),
                transcripts: Vec::new(),
            }],
            sync: SyncNote {
                aligned: true,
                note: String::new(),
            },
        }],
        ungrouped: Vec::new(),
        switcher: None,
        notes: Vec::new(),
    }
}

#[test]
fn clipped_windows_map_from_file_time_to_shoot_time() {
    let mut nile = FakeNile {
        levels: vec![
            crate::nile::AudioLevel {
                start: 10.0,
                peak_millionths: 995_000,
                rms_millionths: 500_000,
            },
            crate::nile::AudioLevel {
                start: 11.0,
                peak_millionths: 995_000,
                rms_millionths: 500_000,
            },
        ],
        calls: Vec::new(),
    };
    let scanned =
        scan_mic(&mut nile, &inventory(10.0), "s1", Seconds::from_integer(1)).expect("scan");
    assert_eq!(
        nile.calls,
        [(
            7,
            Seconds::from_integer(10),
            Seconds::from_integer(20),
            Seconds::from_integer(1)
        )]
    );
    assert_eq!(scanned.seconds, [100.0, 101.0]);
    assert_eq!(scanned.health.clipped_windows, 2);
    assert_eq!(scanned.health.status, crate::model::AudioStatus::Clipped);
}

#[test]
fn a_file_start_offset_is_removed_from_group_time() {
    let mut nile = FakeNile {
        levels: vec![crate::nile::AudioLevel {
            start: 60.0,
            peak_millionths: 995_000,
            rms_millionths: 500_000,
        }],
        calls: Vec::new(),
    };
    let scanned =
        scan_mic(&mut nile, &inventory(50.0), "s1", Seconds::from_integer(1)).expect("scan");
    assert_eq!(scanned.seconds, [110.0]);
}

#[test]
fn a_part_without_audio_is_skipped() {
    let mut inv = inventory(10.0);
    inv.shoots[0].mics[0].parts[0].asset_info.audio = false;
    let mut nile = FakeNile {
        levels: vec![crate::nile::AudioLevel {
            start: 10.0,
            peak_millionths: 995_000,
            rms_millionths: 500_000,
        }],
        calls: Vec::new(),
    };
    let scanned = scan_mic(&mut nile, &inv, "s1", Seconds::from_integer(1)).expect("scan");
    assert!(nile.calls.is_empty());
    assert!(scanned.seconds.is_empty());
}
