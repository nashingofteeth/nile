//! `clipgen audit`: read the plan inputs and print the report.

use crate::cli_args::AuditCommand;

/// Run the audit command.
pub(crate) fn run(command: &AuditCommand) -> Result<(), Box<dyn std::error::Error>> {
    let report = clip_expert::audit_file(
        &command.plan,
        command.words.as_deref(),
        command.subjects.as_deref(),
        command.face_cam,
    )?;
    let Some(rendered) = &command.rendered else {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    };
    let source_start = match &command.source_start {
        Some(value) => Some(value.parse::<f64>().map_err(|_| {
            clip_expert::Error::Invalid(format!("--source-start expects seconds, got {value:?}"))
        })?),
        None => None,
    };
    let plan: serde_json::Value = serde_json::from_slice(&std::fs::read(&command.plan)?)?;
    let plan = plan.get("portrait").cloned().unwrap_or(plan);
    let cuts: Vec<f64> = plan
        .get("actions")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter(|action| action.get("action").and_then(serde_json::Value::as_str) == Some("paste"))
        .filter(|action| action.get("track").and_then(serde_json::Value::as_u64) == Some(0))
        .filter_map(|action| action.get("at").and_then(serde_json::Value::as_f64))
        .filter(|at| *at > 0.0)
        .collect();
    let probe = clip_expert::media::probe_rendered(
        rendered,
        command.source.as_deref(),
        source_start,
        &command.project,
        &command.nile,
        command.probe_fps,
        &cuts,
    )?;
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "audit": report,
            "media": probe,
        }))?
    );
    Ok(())
}
