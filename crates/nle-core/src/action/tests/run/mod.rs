//! Unit tests for the action executor, split by action family.
//!
//! Fixtures and helpers live in the parent test module; each child reaches
//! them and the catalog through `use super::*`.

use super::*;

mod adjustment;
mod annotation;
mod clip;
mod effect;
mod extend;
mod purge;
mod replace;
mod speed;
mod sync;
mod sync_blend;
mod sync_stale;
mod sync_trim;
mod targeting;
mod text;
mod tracks;
mod transition;
