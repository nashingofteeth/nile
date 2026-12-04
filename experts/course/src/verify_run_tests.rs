use super::*;

struct FakeExtractor {
    calls: usize,
}

impl FrameExtractor for FakeExtractor {
    fn extract(
        &mut self,
        _asset: u32,
        _start: f64,
        _duration: f64,
        cam: u32,
        out: &Path,
    ) -> Result<(), CourseError> {
        self.calls += 1;
        let path = out.join(format!("cam{cam}_w{}.ppm", self.calls));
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
    };
    let mut extractor = FakeExtractor { calls: 0 };
    let outcome = run_verify(&inventory(), &coverage(), &options, &mut extractor).expect("verify");
    assert_eq!(extractor.calls, 2);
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
    };
    let mut extractor = FakeExtractor { calls: 0 };
    let outcome = run_verify(&inventory(), &coverage, &options, &mut extractor).expect("verify");
    assert_eq!(extractor.calls, 0);
    assert!(outcome.verify.is_empty());
    assert_eq!(outcome.items["skills.template"]["status"], "covered");
}
