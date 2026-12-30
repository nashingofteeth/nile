//! Report-only checks: which asset each checked frame shows, and what must
//! not appear.

use crate::project::Project;
use crate::report::{FrameSource, SourceSide};

use super::{CheckOutcome, Ctx, failed, passed};

/// `asset`/`group` as the set of asset ids the check expects. A missing group
/// or a payload with neither is unverifiable, not a pass or a fail. `absent`
/// handles its black-only form before calling this.
fn expected_assets(
    project: &Project,
    asset: &Option<u32>,
    group: &Option<u32>,
) -> Result<Vec<u32>, String> {
    match (asset, group) {
        (Some(id), None) => Ok(vec![*id]),
        (None, Some(id)) => {
            let group = project
                .group(*id)
                .ok_or_else(|| format!("media group #{id} not found"))?;
            Ok(group.parts.iter().map(|part| part.asset).collect())
        }
        _ => Err("set exactly one of `asset` or `group`".to_string()),
    }
}

fn describe_assets(assets: &[u32]) -> String {
    match assets {
        [one] => format!("asset #{one}"),
        many => format!(
            "assets {}",
            many.iter()
                .map(|id| format!("#{id}"))
                .collect::<Vec<_>>()
                .join("/")
        ),
    }
}

fn describe_blend(id: u32, a: &Option<SourceSide>, b: &Option<SourceSide>) -> String {
    let side = |side: &Option<SourceSide>| match side {
        Some(side) => format!("#{}", side.asset),
        None => "black".to_string(),
    };
    format!("blend #{id} ({} → {})", side(a), side(b))
}

pub(super) fn check_cam(
    ctx: &Ctx<'_>,
    mut out: CheckOutcome,
    asset: &Option<u32>,
    group: &Option<u32>,
) -> CheckOutcome {
    let want = match expected_assets(ctx.project, asset, group) {
        Ok(want) => want,
        Err(detail) => {
            out.detail = Some(detail);
            return out;
        }
    };
    for &(from, _, span) in &ctx.sections {
        match &span.source {
            FrameSource::Clip { asset, .. } => {
                if !want.contains(asset) {
                    return failed(
                        out,
                        format!(
                            "frame {from} shows asset #{asset}, not {}",
                            describe_assets(&want)
                        ),
                    );
                }
            }
            FrameSource::Blend { id, a, b } => {
                let matches = |side: &Option<SourceSide>| {
                    side.as_ref().is_some_and(|side| want.contains(&side.asset))
                };
                if !matches(a) || !matches(b) {
                    return failed(
                        out,
                        format!(
                            "frame {from} is {}, not {}",
                            describe_blend(*id, a, b),
                            describe_assets(&want)
                        ),
                    );
                }
            }
            FrameSource::Text { id } => {
                return failed(out, format!("frame {from} is text #{id}"));
            }
            FrameSource::Black => return failed(out, format!("frame {from} is black")),
        }
    }
    passed(out)
}

pub(super) fn check_absent(
    ctx: &Ctx<'_>,
    mut out: CheckOutcome,
    asset: &Option<u32>,
    group: &Option<u32>,
    black: bool,
) -> CheckOutcome {
    let want = if asset.is_none() && group.is_none() {
        // `black: true` alone: there is no asset side to match, so an empty
        // set leaves only the black checks below.
        Vec::new()
    } else {
        match expected_assets(ctx.project, asset, group) {
            Ok(want) => want,
            Err(detail) => {
                out.detail = Some(detail);
                return out;
            }
        }
    };
    for &(from, _, span) in &ctx.sections {
        match &span.source {
            FrameSource::Clip { asset, .. } => {
                if want.contains(asset) {
                    return failed(out, format!("frame {from} shows asset #{asset}"));
                }
            }
            FrameSource::Blend { id, a, b } => {
                if let Some(side) = [a, b]
                    .into_iter()
                    .filter_map(|side| side.as_ref())
                    .find(|side| want.contains(&side.asset))
                {
                    return failed(
                        out,
                        format!(
                            "frame {from} is blend #{id} and includes asset #{}",
                            side.asset
                        ),
                    );
                }
                // A blend with a black side is only half picture; `black`
                // mirrors `cam`, where such a side fails.
                if black && (a.is_none() || b.is_none()) {
                    return failed(
                        out,
                        format!("frame {from} is blend #{id} with a black side"),
                    );
                }
            }
            // An opaque text card is its own source: it is neither an asset
            // in `want` nor a black frame. `absent` refuses assets/black, so
            // a text card passes both forms.
            FrameSource::Text { .. } => {}
            FrameSource::Black => {
                if black {
                    return failed(out, format!("frame {from} is black"));
                }
            }
        }
    }
    passed(out)
}
