//! Minimal expert entrypoint: load the manifest, connect, then do the work
//! through `ExpertContext`. Never write `nile.json`/`.nile` or spawn ffmpeg.

use nle_expert_kit::{ExpertContext, Manifest};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let manifest = Manifest::load("experts/template/expert.json".as_ref())?;
    let mut context = ExpertContext::spawn_stdio(manifest, ".")?;
    let _project = context.show()?;
    println!("template expert connected; implement the planner");
    Ok(())
}
