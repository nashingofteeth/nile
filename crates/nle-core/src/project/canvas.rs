//! Named output canvases: the aspect presets `--canvas` accepts.
//!
//! A preset only sets the sequence's output size. It does **not** fit the
//! content: a 16:9 clip on a 9:16 canvas still needs its own crop/scale
//! effects. The model stores [`VideoSettings`]; the name is a CLI/TUI/wire
//! spelling, never stored in `nile.json`.

use std::str::FromStr;

use serde::{Deserialize, Serialize};

use super::VideoSettings;

/// A named output canvas. Every preset keeps the short side at 1080.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CanvasPreset {
    /// 1920×1080, classic landscape.
    #[serde(rename = "16x9")]
    Landscape16x9,
    /// 1080×1920, vertical.
    #[serde(rename = "9x16")]
    Portrait9x16,
    /// 1080×1080, square.
    #[serde(rename = "1x1")]
    Square1x1,
    /// 1080×1350, portrait feed.
    #[serde(rename = "4x5")]
    Portrait4x5,
    /// 1440×1080, classic 4:3.
    #[serde(rename = "4x3")]
    Landscape4x3,
}

impl CanvasPreset {
    /// Every preset, in help order.
    pub const ALL: [Self; 5] = [
        Self::Landscape16x9,
        Self::Portrait9x16,
        Self::Square1x1,
        Self::Portrait4x5,
        Self::Landscape4x3,
    ];

    /// The spelling used by flags, help and the wire.
    pub fn name(self) -> &'static str {
        match self {
            Self::Landscape16x9 => "16x9",
            Self::Portrait9x16 => "9x16",
            Self::Square1x1 => "1x1",
            Self::Portrait4x5 => "4x5",
            Self::Landscape4x3 => "4x3",
        }
    }

    /// The output size this preset names.
    pub fn size(self) -> VideoSettings {
        let (width, height) = match self {
            Self::Landscape16x9 => (1920, 1080),
            Self::Portrait9x16 => (1080, 1920),
            Self::Square1x1 => (1080, 1080),
            Self::Portrait4x5 => (1080, 1350),
            Self::Landscape4x3 => (1440, 1080),
        };
        VideoSettings { width, height }
    }

    /// Parse an exact preset name (`9x16`, `16x9`, …).
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|preset| preset.name() == name)
    }
}

impl FromStr for CanvasPreset {
    type Err = String;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        Self::parse(name).ok_or_else(|| {
            let names: Vec<&str> = Self::ALL.iter().map(|preset| preset.name()).collect();
            format!("unknown canvas {name:?} (use {})", names.join(", "))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_name_their_exact_size() {
        let sizes: Vec<(&str, u32, u32)> = CanvasPreset::ALL
            .iter()
            .map(|preset| (preset.name(), preset.size().width, preset.size().height))
            .collect();
        assert_eq!(
            sizes,
            vec![
                ("16x9", 1920, 1080),
                ("9x16", 1080, 1920),
                ("1x1", 1080, 1080),
                ("4x5", 1080, 1350),
                ("4x3", 1440, 1080),
            ]
        );
        assert_eq!(
            "9x16".parse::<CanvasPreset>(),
            Ok(CanvasPreset::Portrait9x16)
        );
        assert!("9:16".parse::<CanvasPreset>().is_err());
        assert_eq!(
            serde_json::to_string(&CanvasPreset::Portrait9x16).unwrap(),
            "\"9x16\""
        );
    }

    #[test]
    fn every_preset_serde_name_matches_its_flag_name() {
        for preset in CanvasPreset::ALL {
            assert_eq!(
                serde_json::to_value(preset).expect("preset"),
                serde_json::Value::String(preset.name().into())
            );
        }
    }
}
