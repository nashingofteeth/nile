use super::*;
use crate::time::Seconds;

mod crop;
mod effect_stack;
mod effects;
mod keyed_effect;
mod matte_geometry;
mod model;
mod text;

fn clip(id: u32, dur: i64) -> Segment {
    Segment::Clip(Clip {
        id,
        asset: 1,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(dur),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    })
}

fn gap(dur: i64) -> Segment {
    Segment::Gap(Gap {
        duration: Seconds::from_integer(dur),
    })
}
