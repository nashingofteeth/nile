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
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}
