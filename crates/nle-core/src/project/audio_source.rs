//! Where a sequence's sound comes from.
//!
//! `Mix` is the historical behaviour: a video clip's embedded audio joins
//! the audio tracks in the programme mix. `Tracks` uses the audio tracks
//! only, so a camera's scratch sound can stay out of a derived clip that has
//! its own mic.

use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// Which tracks contribute sound to a sequence's export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioSource {
    /// Mix every unmuted track's audio: embedded video sound plus audio
    /// tracks. The historical behaviour and the default.
    #[default]
    Mix,
    /// Audio tracks only; video clips contribute picture but no sound.
    Tracks,
}

impl AudioSource {
    /// Every source, in help order.
    pub const ALL: [Self; 2] = [Self::Mix, Self::Tracks];

    /// The spelling used by flags, help and the wire.
    pub fn label(self) -> &'static str {
        match self {
            Self::Mix => "mix",
            Self::Tracks => "tracks",
        }
    }

    /// Parse an exact source name (`mix`, `tracks`).
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|source| source.label() == name)
    }
}

impl FromStr for AudioSource {
    type Err = String;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        Self::parse(name).ok_or_else(|| {
            let names: Vec<&str> = Self::ALL.iter().map(|source| source.label()).collect();
            format!("unknown audio source {name:?} (use {})", names.join(", "))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_and_parsing_round_trip() {
        for source in AudioSource::ALL {
            assert_eq!(AudioSource::parse(source.label()), Some(source));
            assert_eq!(source.label().parse::<AudioSource>(), Ok(source));
        }
        assert_eq!(AudioSource::default(), AudioSource::Mix);
        assert!(AudioSource::parse("both").is_none());
    }
}
