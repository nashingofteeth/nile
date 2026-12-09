use super::*;
use crate::visual::EvidenceScore;

struct FakeExtractor {
    calls: Vec<(u32, f64, f64, u32)>,
}

impl FrameExtractor for FakeExtractor {
    fn extract(
        &mut self,
        asset: u32,
        start: f64,
        duration: f64,
        cam: u32,
        out: &Path,
    ) -> Result<(), CourseError> {
        self.calls.push((asset, start, duration, cam));
        let path = out.join(format!("cam{cam}_w{}.ppm", self.calls.len()));
        std::fs::write(
            path,
            [
                b"P6\n2 1\n255\n".as_slice(),
                &[100u8, 100, 100, 101, 101, 101],
            ]
            .concat(),
        )
        .expect("ppm");
        Ok(())
    }
}

fn coverage() -> BTreeMap<String, serde_json::Value> {
    BTreeMap::from([(
        "skills.template".to_string(),
        serde_json::json!({
            "id": "skills.template",
            "title": "Cut out a template",
            "section": "Skills",
            "expect": "cut a template",
            "status": "covered",
            "underlying": "covered",
            "spoken": true,
            "demo": true,
            "clarity": "clear",
            "flags": [],
            "reasons": [],
            "hits": [{"shoot":"s1","start":100,"end":110,"kind":"demo","confidence":0.9,"quote":"cut the template"}],
            "flubs": [],
            "signals": [],
            "hasClearTeach": true,
            "hasTeach": true,
            "demoStyle": "hands",
            "delivery": {"needsRerecord":false,"clearFumbled":false,"unclearTeach":[],"flubs":[]}
        }),
    )])
}

fn inventory() -> VerifyInventory {
    serde_json::from_value(serde_json::json!({
        "shoots": [{
            "shoot": "s1",
            "cameras": [
                {"number": 1, "parts": [{"asset": 1, "group_start": "0/1", "duration": "1000/1"}]},
                {"number": 2, "parts": [{"asset": 2, "group_start": "0/1", "duration": "1000/1"}]}
            ]
        }]
    }))
    .expect("inventory")
}

#[test]
fn extraction_and_cv_apply_a_visual_and_write_verify_entries() {
    let dir = tempfile::tempdir().expect("temp dir");
    let options = VerifyOptions {
        out: dir.path().join("evidence"),
        pad: 10.0,
        max: 2,
        cameras: vec![1, 2],
        cv: CvOptions::default(),
        score: ScoreOptions::default(),
        force: false,
        cache_key: String::new(),
    };
    let mut extractor = FakeExtractor { calls: Vec::new() };
    let outcome = run_verify(
        &inventory(),
        &coverage(),
        &BTreeMap::new(),
        &options,
        &mut extractor,
    )
    .expect("verify");
    assert_eq!(extractor.calls.len(), 2);
    assert_eq!(extractor.calls[0], (1, 90.0, 30.0, 1));
    assert_eq!(extractor.calls[1], (2, 90.0, 30.0, 2));
    let item = &outcome.items["skills.template"];
    assert_eq!(item["status"], "covered");
    assert_eq!(item["visual"]["verdict"], "live");
    assert_eq!(item["visualStale"], false);
    let entry = &outcome.verify["skills.template"];
    assert_eq!(entry.signature, "s1@90-120");
    assert_eq!(entry.frames, 2);
    assert_eq!(entry.windows.len(), 1);
    assert!(
        entry
            .sheet
            .as_deref()
            .is_some_and(|sheet| sheet.ends_with("sheet.ppm"))
    );
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert!(
        dir.path()
            .join("evidence/skills.template/sheet.ppm")
            .exists()
    );
}

#[test]
fn a_camera_group_skips_its_audio_only_part() {
    let dir = tempfile::tempdir().expect("temp dir");
    let options = VerifyOptions {
        out: dir.path().join("evidence"),
        pad: 10.0,
        max: 2,
        cameras: vec![1, 2],
        cv: CvOptions::default(),
        score: ScoreOptions::default(),
        force: false,
        cache_key: String::new(),
    };
    let inventory: VerifyInventory = serde_json::from_value(serde_json::json!({
        "shoots": [{
            "shoot": "s1",
            "cameras": [
                {"number": 1, "parts": [
                    {"asset": 1, "group_start": "0/1", "duration": "1000/1",
                     "asset_info": {"id": 1, "path": "video.mp4", "width": 640, "height": 360,
                                    "audio": true, "sample_rate": 48000, "channels": 2}},
                    {"asset": 9, "group_start": "0/1", "duration": "1000/1",
                     "asset_info": {"id": 9, "path": "audio.wav", "width": null, "height": null,
                                    "audio": true, "sample_rate": 48000, "channels": 2}}
                ]},
                {"number": 2, "parts": [
                    {"asset": 2, "group_start": "0/1", "duration": "1000/1",
                     "asset_info": {"id": 2, "path": "video2.mp4", "width": 640, "height": 360,
                                    "audio": true, "sample_rate": 48000, "channels": 2}}
                ]}
            ]
        }]
    }))
    .expect("inventory");
    let mut extractor = FakeExtractor { calls: Vec::new() };
    run_verify(
        &inventory,
        &coverage(),
        &BTreeMap::new(),
        &options,
        &mut extractor,
    )
    .expect("verify");
    assert_eq!(extractor.calls.len(), 2);
    assert!(
        !extractor.calls.iter().any(|call| call.0 == 9),
        "{:?}",
        extractor.calls
    );
}

#[test]
fn an_item_without_windows_is_left_alone() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut coverage = coverage();
    coverage.get_mut("skills.template").expect("item")["hits"] = serde_json::json!([]);
    coverage.get_mut("skills.template").expect("item")["steps"] = serde_json::json!([]);
    let options = VerifyOptions {
        out: dir.path().join("evidence"),
        pad: 10.0,
        max: 2,
        cameras: vec![1, 2],
        cv: CvOptions::default(),
        score: ScoreOptions::default(),
        force: false,
        cache_key: String::new(),
    };
    let mut extractor = FakeExtractor { calls: Vec::new() };
    let outcome = run_verify(
        &inventory(),
        &coverage,
        &BTreeMap::new(),
        &options,
        &mut extractor,
    )
    .expect("verify");
    assert!(extractor.calls.is_empty());
    assert!(outcome.verify.is_empty());
    assert_eq!(outcome.items["skills.template"]["status"], "covered");
}

struct FailingExtractor;

impl FrameExtractor for FailingExtractor {
    fn extract(&mut self, _: u32, _: f64, _: f64, _: u32, _: &Path) -> Result<(), CourseError> {
        Err(CourseError::Invalid("extract failed".into()))
    }
}

#[test]
fn coverage_ids_are_confined_to_the_evidence_root() {
    let dir = tempfile::tempdir().expect("temp dir");
    let victim = dir.path().join("victim");
    std::fs::create_dir(&victim).expect("victim");
    std::fs::write(victim.join("marker"), "keep").expect("marker");
    let coverage = BTreeMap::from([(
        "../victim".to_string(),
        coverage()["skills.template"].clone(),
    )]);
    let options = VerifyOptions {
        out: dir.path().join("evidence"),
        pad: 10.0,
        max: 2,
        cameras: vec![1, 2],
        cv: CvOptions::default(),
        score: ScoreOptions::default(),
        force: false,
        cache_key: String::new(),
    };
    let mut extractor = FakeExtractor { calls: Vec::new() };
    let outcome = run_verify(
        &inventory(),
        &coverage,
        &BTreeMap::new(),
        &options,
        &mut extractor,
    )
    .expect("verify");
    assert!(extractor.calls.is_empty());
    assert_eq!(outcome.errors.len(), 1);
    assert!(outcome.errors[0].error.contains("path component"));
    assert!(victim.join("marker").exists());
}

#[test]
fn a_second_verify_rebases_before_applying_the_visual() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut coverage = coverage();
    let item = coverage.get_mut("skills.template").expect("item");
    item["status"] = serde_json::json!("unusable");
    item["flags"] = serde_json::json!(["unusable"]);
    item["reasons"] = serde_json::json!(["the sampled footage is black on the work cams"]);
    item["visual"] = serde_json::json!({"verdict":"unusable"});
    item["preVisual"] = serde_json::json!({
        "status":"covered", "flags":[], "reasons":[]
    });
    let options = VerifyOptions {
        out: dir.path().join("evidence"),
        pad: 10.0,
        max: 2,
        cameras: vec![1, 2],
        cv: CvOptions::default(),
        score: ScoreOptions::default(),
        force: false,
        cache_key: String::new(),
    };
    let mut extractor = FakeExtractor { calls: Vec::new() };
    let outcome = run_verify(
        &inventory(),
        &coverage,
        &BTreeMap::new(),
        &options,
        &mut extractor,
    )
    .expect("verify");
    let item = &outcome.items["skills.template"];
    assert_eq!(item["status"], "covered");
    assert_eq!(item["visual"]["verdict"], "live");
    assert_eq!(item["flags"], serde_json::json!([]));
    assert_eq!(item["reasons"], serde_json::json!([]));
}

#[test]
fn missing_work_cams_are_not_a_live_verification() {
    let dir = tempfile::tempdir().expect("temp dir");
    let inventory: VerifyInventory = serde_json::from_value(serde_json::json!({
        "shoots": [{
            "shoot": "s1",
            "cameras": [
                {"number": 1, "parts": [{"asset": 1, "group_start": "0/1", "duration": "1000/1"}]}
            ]
        }]
    }))
    .expect("inventory");
    let options = VerifyOptions {
        out: dir.path().join("evidence"),
        pad: 10.0,
        max: 2,
        cameras: vec![1, 2],
        cv: CvOptions::default(),
        score: ScoreOptions::default(),
        force: false,
        cache_key: String::new(),
    };
    let mut extractor = FakeExtractor { calls: Vec::new() };
    let outcome = run_verify(
        &inventory,
        &coverage(),
        &BTreeMap::new(),
        &options,
        &mut extractor,
    )
    .expect("verify");
    assert_eq!(
        outcome.items["skills.template"]["visual"]["verdict"],
        "unknown"
    );
    assert_eq!(outcome.items["skills.template"]["visualStale"], true);
    assert!(
        outcome
            .errors
            .iter()
            .any(|error| error.error.contains("work-cam"))
    );
}

#[test]
fn an_all_failed_run_stays_stale() {
    let dir = tempfile::tempdir().expect("temp dir");
    let options = VerifyOptions {
        out: dir.path().join("evidence"),
        pad: 10.0,
        max: 2,
        cameras: vec![1, 2],
        cv: CvOptions::default(),
        score: ScoreOptions::default(),
        force: false,
        cache_key: String::new(),
    };
    let mut extractor = FailingExtractor;
    let outcome = run_verify(
        &inventory(),
        &coverage(),
        &BTreeMap::new(),
        &options,
        &mut extractor,
    )
    .expect("verify");
    assert_eq!(outcome.items["skills.template"]["visualStale"], true);
    assert_eq!(outcome.errors.len(), 2);
}

#[test]
fn a_thin_coverage_item_is_a_per_item_error() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut coverage = coverage();
    coverage.insert("thin".into(), serde_json::json!({"hits": []}));
    let options = VerifyOptions {
        out: dir.path().join("evidence"),
        pad: 10.0,
        max: 2,
        cameras: vec![1, 2],
        cv: CvOptions::default(),
        score: ScoreOptions::default(),
        force: false,
        cache_key: String::new(),
    };
    let mut extractor = FakeExtractor { calls: Vec::new() };
    let outcome = run_verify(
        &inventory(),
        &coverage,
        &BTreeMap::new(),
        &options,
        &mut extractor,
    )
    .expect("verify");
    assert!(outcome.errors.iter().any(|error| error.item == "thin"));
    assert!(outcome.verify.contains_key("skills.template"));
}

#[test]
fn a_window_straddling_parts_extracts_the_intersection() {
    let dir = tempfile::tempdir().expect("temp dir");
    let inventory: VerifyInventory = serde_json::from_value(serde_json::json!({
        "shoots": [{
            "shoot": "s1",
            "cameras": [{"number": 2, "parts": [
                {"asset": 2, "group_start": "0/1", "duration": "100/1"},
                {"asset": 3, "group_start": "100/1", "duration": "100/1"}
            ]}]
        }]
    }))
    .expect("inventory");
    let options = VerifyOptions {
        out: dir.path().join("evidence"),
        pad: 10.0,
        max: 2,
        cameras: vec![2],
        cv: CvOptions::default(),
        score: ScoreOptions::default(),
        force: false,
        cache_key: String::new(),
    };
    let mut extractor = FakeExtractor { calls: Vec::new() };
    run_verify(
        &inventory,
        &coverage(),
        &BTreeMap::new(),
        &options,
        &mut extractor,
    )
    .expect("verify");
    assert_eq!(
        extractor
            .calls
            .iter()
            .map(|(asset, start, duration, _)| (*asset, *start, *duration))
            .collect::<Vec<_>>(),
        [(2, 90.0, 10.0), (3, 0.0, 20.0)]
    );
}

#[test]
fn part_file_start_is_added_to_the_source_start() {
    let dir = tempfile::tempdir().expect("temp dir");
    let inventory: VerifyInventory = serde_json::from_value(serde_json::json!({
        "shoots": [{
            "shoot": "s1",
            "cameras": [{"number": 1, "parts": [{
                "asset": 1, "group_start": "0/1", "file_start": "100/1", "duration": "1000/1"
            }]}]
        }]
    }))
    .expect("inventory");
    let options = VerifyOptions {
        out: dir.path().join("evidence"),
        pad: 10.0,
        max: 2,
        cameras: vec![1],
        cv: CvOptions::default(),
        score: ScoreOptions::default(),
        force: false,
        cache_key: String::new(),
    };
    let mut extractor = FakeExtractor { calls: Vec::new() };
    run_verify(
        &inventory,
        &coverage(),
        &BTreeMap::new(),
        &options,
        &mut extractor,
    )
    .expect("verify");
    assert_eq!(extractor.calls, [(1, 190.0, 30.0, 1)]);
}

#[test]
fn a_legacy_unusable_item_keeps_its_pre_visual_status() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut coverage = coverage();
    let item = coverage.get_mut("skills.template").expect("item");
    item["status"] = serde_json::json!("unusable");
    item["underlying"] = serde_json::json!("covered");
    item["clarity"] = serde_json::json!("contradictory");
    item["visual"] = serde_json::json!({"verdict":"unusable"});
    let options = VerifyOptions {
        out: dir.path().join("evidence"),
        pad: 10.0,
        max: 2,
        cameras: vec![1, 2],
        cv: CvOptions::default(),
        score: ScoreOptions::default(),
        force: false,
        cache_key: String::new(),
    };
    let mut extractor = FakeExtractor { calls: Vec::new() };
    let outcome = run_verify(
        &inventory(),
        &coverage,
        &BTreeMap::new(),
        &options,
        &mut extractor,
    )
    .expect("verify");
    assert_eq!(
        outcome.items["skills.template"]["status"],
        "unclear-delivery"
    );
    assert_eq!(
        outcome.items["skills.template"]["preVisual"]["status"],
        "unclear-delivery"
    );
}

#[test]
fn a_failed_run_clears_the_old_sheet() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut coverage = coverage();
    coverage.get_mut("skills.template").expect("item")["sheet"] =
        serde_json::json!("old/sheet.ppm");
    let options = VerifyOptions {
        out: dir.path().join("evidence"),
        pad: 10.0,
        max: 2,
        cameras: vec![1, 2],
        cv: CvOptions::default(),
        score: ScoreOptions::default(),
        force: false,
        cache_key: String::new(),
    };
    let mut extractor = FailingExtractor;
    let outcome = run_verify(
        &inventory(),
        &coverage,
        &BTreeMap::new(),
        &options,
        &mut extractor,
    )
    .expect("verify");
    assert!(outcome.items["skills.template"].get("sheet").is_none());
    assert_eq!(outcome.items["skills.template"]["visualStale"], true);
}

#[test]
fn a_legacy_step_pass_keeps_its_underlying_status() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut coverage = coverage();
    let item = coverage.get_mut("skills.template").expect("item");
    item["status"] = serde_json::json!("unusable");
    item["underlying"] = serde_json::json!("covered");
    item["clarity"] = serde_json::json!("unclear");
    item["hasClearTeach"] = serde_json::json!(false);
    item["hasTeach"] = serde_json::json!(true);
    item["steps"] = serde_json::json!([{
        "step":"freezer","label":"Freeze","need":"shown","status":"shown",
        "shoot":"s1","start":100,"end":110,"quote":"iron",
        "assessed":true
    }]);
    item["visual"] = serde_json::json!({"verdict":"unusable"});
    let options = VerifyOptions {
        out: dir.path().join("evidence"),
        pad: 10.0,
        max: 2,
        cameras: vec![1, 2],
        cv: CvOptions::default(),
        score: ScoreOptions::default(),
        force: false,
        cache_key: String::new(),
    };
    let mut extractor = FakeExtractor { calls: Vec::new() };
    let outcome = run_verify(
        &inventory(),
        &coverage,
        &BTreeMap::new(),
        &options,
        &mut extractor,
    )
    .expect("verify");
    assert_eq!(outcome.items["skills.template"]["status"], "covered");
}

#[test]
fn a_matching_verify_signature_reuses_evidence_without_extraction() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut options = VerifyOptions {
        out: dir.path().join("evidence"),
        pad: 10.0,
        max: 2,
        cameras: vec![1, 2],
        cv: CvOptions::default(),
        score: ScoreOptions::default(),
        force: false,
        cache_key: String::new(),
    };
    let mut first = FakeExtractor { calls: Vec::new() };
    let one = run_verify(
        &inventory(),
        &coverage(),
        &BTreeMap::new(),
        &options,
        &mut first,
    )
    .expect("first");
    let mut failing = FailingExtractor;
    let two = run_verify(
        &inventory(),
        &coverage(),
        &one.verify,
        &options,
        &mut failing,
    )
    .expect("cached");
    assert_eq!(two.cached, 1);
    assert_eq!(two.items["skills.template"]["visual"]["verdict"], "live");
    assert!(two.errors.is_empty());

    options.force = true;
    let forced = run_verify(
        &inventory(),
        &coverage(),
        &one.verify,
        &options,
        &mut failing,
    )
    .expect("forced");
    assert_eq!(forced.cached, 0);
    assert!(!forced.errors.is_empty());
    assert_eq!(forced.items["skills.template"]["visualStale"], true);
}

#[test]
fn an_unknown_or_changed_cache_does_not_reuse() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut options = VerifyOptions {
        out: dir.path().join("evidence"),
        pad: 10.0,
        max: 2,
        cameras: vec![1, 2],
        cv: CvOptions::default(),
        score: ScoreOptions::default(),
        force: false,
        cache_key: "default".into(),
    };
    let mut first = FakeExtractor { calls: Vec::new() };
    let one = run_verify(
        &inventory(),
        &coverage(),
        &BTreeMap::new(),
        &options,
        &mut first,
    )
    .expect("first");

    let mut unknown = one.verify.clone();
    unknown
        .get_mut("skills.template")
        .expect("entry")
        .visual
        .verdict = Some("unknown".into());
    unknown.get_mut("skills.template").expect("entry").frames = 0;
    let mut failing = FailingExtractor;
    let outcome =
        run_verify(&inventory(), &coverage(), &unknown, &options, &mut failing).expect("unknown");
    assert_eq!(outcome.cached, 0);
    assert_eq!(outcome.items["skills.template"]["visualStale"], true);

    options.cache_key = "different".into();
    let outcome = run_verify(
        &inventory(),
        &coverage(),
        &one.verify,
        &options,
        &mut failing,
    )
    .expect("changed options");
    assert_eq!(outcome.cached, 0);
    assert_eq!(outcome.items["skills.template"]["visualStale"], true);
}

#[test]
fn a_missing_cached_sheet_is_dropped_from_the_verify_document() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut options = VerifyOptions {
        out: dir.path().join("first"),
        pad: 10.0,
        max: 2,
        cameras: vec![1, 2],
        cv: CvOptions::default(),
        score: ScoreOptions::default(),
        force: false,
        cache_key: "same".into(),
    };
    let mut first = FakeExtractor { calls: Vec::new() };
    let one = run_verify(
        &inventory(),
        &coverage(),
        &BTreeMap::new(),
        &options,
        &mut first,
    )
    .expect("first");
    options.out = dir.path().join("second");
    let mut failing = FailingExtractor;
    let two = run_verify(
        &inventory(),
        &coverage(),
        &one.verify,
        &options,
        &mut failing,
    )
    .expect("cached");
    assert_eq!(two.cached, 1);
    assert!(two.verify["skills.template"].sheet.is_none());
    assert!(two.items["skills.template"].get("sheet").is_none());
}

#[test]
fn a_changed_signature_or_missing_visual_does_not_reuse() {
    let dir = tempfile::tempdir().expect("temp dir");
    let options = VerifyOptions {
        out: dir.path().join("evidence"),
        pad: 10.0,
        max: 2,
        cameras: vec![1, 2],
        cv: CvOptions::default(),
        score: ScoreOptions::default(),
        force: false,
        cache_key: "same".into(),
    };
    let mut first = FakeExtractor { calls: Vec::new() };
    let one = run_verify(
        &inventory(),
        &coverage(),
        &BTreeMap::new(),
        &options,
        &mut first,
    )
    .expect("first");

    let mut missing = one.verify.clone();
    missing
        .get_mut("skills.template")
        .expect("entry")
        .visual
        .verdict = None;
    let mut failing = FailingExtractor;
    let outcome = run_verify(&inventory(), &coverage(), &missing, &options, &mut failing)
        .expect("missing visual");
    assert_eq!(outcome.cached, 0);

    let mut changed = coverage();
    changed.get_mut("skills.template").expect("item")["hits"][0]["start"] = serde_json::json!(200);
    let outcome = run_verify(&inventory(), &changed, &one.verify, &options, &mut failing)
        .expect("changed signature");
    assert_eq!(outcome.cached, 0);
}

fn score(faces_available: bool, face_share: Option<f64>) -> EvidenceScore {
    EvidenceScore {
        verdict: VisualVerdict::Live,
        live_share: 1.0,
        motion_share: 1.0,
        black_share: 0.0,
        face_share,
        faces_available,
        cams: BTreeMap::new(),
        notes: vec!["face detection unavailable".into()],
    }
}

#[test]
fn unavailable_faces_are_marked_in_the_visual() {
    let visual = visual_from(score(false, None));
    assert_eq!(
        visual.extra.get("facesAvailable"),
        Some(&serde_json::json!(false))
    );
    assert!(!visual.extra.contains_key("faceShare"), "{visual:?}");
}

#[test]
fn available_faces_keep_the_face_share() {
    let visual = visual_from(score(true, Some(1.0)));
    assert_eq!(visual.extra.get("faceShare"), Some(&serde_json::json!(1.0)));
    assert!(!visual.extra.contains_key("facesAvailable"), "{visual:?}");
}
