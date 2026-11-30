//! How a clip's picture is fitted to the sequence canvas.
//!
//! `Stretch` is the historical behaviour (scale every clip to the canvas,
//! ignoring aspect) and stays the default, so an old project keeps its exact
//! render. `Contain` letterboxes/pillarboxes; `Cover` centre-crops.

use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// How a clip's picture maps onto the sequence canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Fit {
    /// Scale to the canvas, ignoring the source aspect. The historical
    /// behaviour and the default.
    #[default]
    Stretch,
    /// Preserve aspect and pad to the canvas (black on the base, transparent
    /// on an overlay).
    Contain,
    /// Preserve aspect and centre-crop to the canvas.
    Cover,
}

impl Fit {
    /// Every fit, in help order.
    pub const ALL: [Self; 3] = [Self::Stretch, Self::Contain, Self::Cover];

    /// The spelling used by flags, help and the wire.
    pub fn label(self) -> &'static str {
        match self {
            Self::Stretch => "stretch",
            Self::Contain => "contain",
            Self::Cover => "cover",
        }
    }

    /// Parse an exact fit name (`stretch`, `contain`, `cover`).
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|fit| fit.label() == name)
    }
}

impl FromStr for Fit {
    type Err = String;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        Self::parse(name).ok_or_else(|| {
            let names: Vec<&str> = Self::ALL.iter().map(|fit| fit.label()).collect();
            format!("unknown fit {name:?} (use {})", names.join(", "))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_names_round_trip_through_serde() {
        for fit in Fit::ALL {
            assert_eq!(fit.label().parse::<Fit>(), Ok(fit));
            assert_eq!(
                serde_json::to_value(fit).expect("fit"),
                serde_json::Value::String(fit.label().into())
            );
        }
        assert_eq!(Fit::default(), Fit::Stretch);
        assert!("fit".parse::<Fit>().is_err());
    }
}
