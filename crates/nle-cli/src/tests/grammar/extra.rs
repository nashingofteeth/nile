#[test]
fn the_long_version_names_every_schema() {
    let text = crate::cli::long_version();
    for want in [
        format!("project v{}", nle_core::project::PROJECT_VERSION),
        format!("history v{}", nle_core::edit::HISTORY_VERSION),
        format!("protocol v{}", nle_protocol::PROTOCOL_VERSION),
        format!("render {}", crate::proxy::RENDER_VERSION),
        format!("evidence {}", crate::cmd::frames::EVIDENCE_VERSION),
    ] {
        assert!(text.contains(&want), "missing {want:?} in {text:?}");
    }
}
