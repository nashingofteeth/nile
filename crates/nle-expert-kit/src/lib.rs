//! Shared conventions for nile experts.
//!
//! An expert is a toolkit over the nile protocol, not a second engine. This
//! crate owns the parts every expert repeats: the `expert.json` manifest, the
//! capability check against a server's `hello.methods`, and (in later slices)
//! the protocol client, intent drafts and the expert-owned state directory.
//!
//! nile itself never reads an expert manifest; the kit refuses to start on a
//! mismatch before the expert touches a project.

#![warn(missing_docs)]

pub mod manifest;

pub use manifest::{CapabilityError, Manifest, ManifestError};
