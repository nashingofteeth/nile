//! `clipgen`: plan, propose, seed and deliver the clip expert's slice.

use std::path::PathBuf;
use std::time::Duration;

use clap::{Parser, Subcommand};
use clip_expert::{SelectOptions, TranscriptFixture};
use nle_core::{Seconds, parse_time};
use nle_expert_kit::{ExpertContext, Manifest};

#[derive(Parser)]
#[command(name = "clipgen", version, about = "deterministic social-clip expert")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Select a candidate and print the plan without proposing it
    Plan(Common),
    /// Select a candidate and propose the kit intent
    Propose(Common),
    /// Store a checked-in transcript fixture through analysis.add
    Seed {
        #[command(flatten)]
        common: Common,
        /// Transcript fixture JSON (asset file name + timed words)
        #[arg(long, value_name = "FILE")]
        transcript: PathBuf,
    },
    /// Apply an approved intent, export it, check it, and write the report
    Deliver {
        #[command(flatten)]
        common: Common,
        /// The intent id from `clipgen propose`
        #[arg(long)]
        intent: u64,
        /// Output path relative to the expert workspace
        #[arg(long, value_name = "PATH")]
        output: Option<PathBuf>,
        /// Seconds to wait for the render job
        #[arg(long, default_value_t = 300)]
        timeout: u64,
    },
}

#[derive(clap::Args)]
struct Common {
    /// Project directory (it must contain nile.json or .nile/config.json)
    #[arg(long, value_name = "DIR")]
    project: PathBuf,
    /// Expert manifest
    #[arg(long, value_name = "FILE", default_value = "experts/clip/expert.json")]
    manifest: PathBuf,
    /// Longest gap inside one transcript run
    #[arg(long, value_name = "TIME")]
    max_gap: Option<String>,
    /// Longest candidate window before padding
    #[arg(long, value_name = "TIME")]
    max_span: Option<String>,
    /// Silent head/tail around the chosen words
    #[arg(long, value_name = "TIME")]
    padding: Option<String>,
}

fn main() {
    // `Termination` for `Result` prints the error with `Debug` (`NoBaseRate`).
    // A CLI failure must show the human-facing `Display` message instead.
    if let Err(error) = run() {
        eprintln!("Error: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    match cli.command {
        Command::Plan(common) => {
            let options = options(&common)?;
            let mut context = open(&common)?;
            let plan = clip_expert::plan(&mut context, &options)?;
            println!("{}", serde_json::to_string_pretty(&plan)?);
        }
        Command::Propose(common) => {
            let options = options(&common)?;
            let mut context = open(&common)?;
            let proposal = clip_expert::propose(&mut context, &options)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "intent": proposal.intent,
                    "plan": proposal.plan,
                }))?
            );
        }
        Command::Seed { common, transcript } => {
            let fixture = TranscriptFixture::load(&transcript)?;
            let mut context = open(&common)?;
            let result = clip_expert::seed_transcript(&mut context, &fixture)?;
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Command::Deliver {
            common,
            intent,
            output,
            timeout,
        } => {
            let mut context = open(&common)?;
            let delivery =
                clip_expert::deliver(&mut context, intent, output, Duration::from_secs(timeout))?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "artifact": delivery.artifact,
                    "report": delivery.report,
                }))?
            );
        }
    }
    Ok(())
}

fn open(common: &Common) -> Result<ExpertContext, Box<dyn std::error::Error>> {
    let manifest = Manifest::load(&common.manifest)?;
    Ok(ExpertContext::spawn_stdio(manifest, &common.project)?)
}

fn options(common: &Common) -> Result<SelectOptions, Box<dyn std::error::Error>> {
    let mut options = SelectOptions::default();
    if let Some(value) = &common.max_gap {
        options.max_gap = time(value)?;
    }
    if let Some(value) = &common.max_span {
        options.max_span = time(value)?;
    }
    if let Some(value) = &common.padding {
        options.padding = time(value)?;
    }
    Ok(options)
}

fn time(value: &str) -> Result<Seconds, clip_expert::Error> {
    parse_time(value).map_err(|error| clip_expert::Error::Invalid(error.to_string()))
}
