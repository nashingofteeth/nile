use super::*;
use nle_core::Action;

// A shell editing the legacy adjacent history sidecar is a foreign write too;
// it is seen, named and adopted rather than hidden behind a stale save.
#[test]
fn a_foreign_legacy_history_write_is_seen_and_adopted() {
    let path = temp_project_path("legacy-history-watch");
    watchable_project().save(&path).unwrap();
    let mut doc = nle_core::Document::new(Project::load(&path).unwrap());
    doc.edit(&Action::Split { track: 0, at: 1.0 }, 0.0, &mut None)
        .unwrap();
    doc.save_history(&path).unwrap();
    let current = nle_core::Histories::sidecar_path(&path);
    let legacy = nle_store::state::legacy_history_path(&path);
    std::fs::copy(&current, &legacy).unwrap();
    std::fs::remove_file(&current).unwrap();

    let mut app = App::with_session(Session::load(&path).unwrap());
    assert_eq!(app.project.depth(), 1, "loaded the legacy stack");
    assert!(
        !app.external_change(),
        "we start in sync with the legacy sidecar"
    );

    let mut foreign = nle_core::Document::new(Project::load(&path).unwrap());
    foreign
        .edit(&Action::Split { track: 0, at: 1.0 }, 0.0, &mut None)
        .unwrap();
    foreign
        .edit(
            &Action::TrackAdd {
                kind: TrackKind::Audio,
            },
            0.0,
            &mut None,
        )
        .unwrap();
    foreign.save_history(&path).unwrap();
    std::fs::copy(&current, &legacy).unwrap();
    std::fs::remove_file(&current).unwrap();

    let name = legacy.file_name().unwrap().to_str().unwrap().to_string();
    assert!(app.external_change(), "the foreign legacy write is seen");
    assert_eq!(app.foreign_file(), Some(name));
    assert!(watch_foreign(&mut app), "Normal mode adopts it right away");
    reload_project(&mut app, &FakeMpv::new(), true).unwrap();
    assert_eq!(
        app.project.depth(),
        2,
        "the adopted legacy stack has the foreign depth"
    );
    assert!(
        app.project
            .history()
            .expect("direct history")
            .log()
            .iter()
            .any(|entry| entry.desc.contains("added track")),
        "the adopted stack carries the foreign edit"
    );
    assert!(!app.external_change(), "the watch re-baselines");
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(&legacy);
    let _ = std::fs::remove_file(&current);
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}

#[test]
fn a_foreign_legacy_register_write_is_seen() {
    let path = temp_project_path("legacy-register-watch");
    let p = watchable_project();
    p.save(&path).unwrap();
    let reg = nle_core::Register::of(
        &p,
        TimelineSegment::Gap(TimelineGap {
            duration: Seconds::from_integer(2),
        }),
    );
    nle_store::save_register(&path, Some(&reg)).unwrap();
    let current = nle_store::register_path(&path);
    let legacy = nle_store::state::legacy_clipboard_path(&path);
    std::fs::copy(&current, &legacy).unwrap();
    std::fs::remove_file(&current).unwrap();
    let app = App::new(watchable_project(), path.clone());
    assert_eq!(app.project.register(), Some(&reg));
    assert!(!app.external_change(), "we start in sync");

    std::fs::write(&legacy, b"{}\n").unwrap();
    let name = legacy.file_name().unwrap().to_str().unwrap().to_string();
    assert!(app.external_change(), "the legacy clipboard write is seen");
    assert_eq!(app.foreign_file(), Some(name));
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(&legacy);
    let _ = std::fs::remove_file(&current);
}
