use crate::cmd::export::QualityPreset;
use clap::Subcommand;
use nle_core::{AudioSource, CanvasPreset, Fit};

/// Sequence subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum SequenceCmd {
    /// List sequences (id, name, settings, active marker)
    Ls,
    /// Add an empty sequence (not active)
    Add {
        /// Display name
        name: String,
        /// Output width in pixels (must accompany --height)
        #[arg(long)]
        width: Option<u32>,
        /// Output height in pixels (must accompany --width)
        #[arg(long)]
        height: Option<u32>,
        /// Named canvas: 16x9, 9x16, 1x1, 4x5, 4x3 (sets both dimensions)
        #[arg(long, value_name = "PRESET", conflicts_with_all = ["width", "height"])]
        canvas: Option<CanvasPreset>,
        /// Output frame rate (e.g. 30000/1001, 29.97, 24)
        #[arg(long, value_name = "RATE")]
        fps: Option<String>,
        /// How clips fit the canvas: stretch, contain, cover
        #[arg(long, value_name = "FIT")]
        fit: Option<Fit>,
        /// Default export tier: preview, balanced, max
        #[arg(long, value_enum)]
        preset: Option<QualityPreset>,
    },
    /// Copy a sequence's timeline into a new sequence (not active)
    Derive {
        /// Source sequence id (from `nile sequence ls`)
        #[arg(long)]
        from: u32,
        /// Display name for the copy
        #[arg(long)]
        name: String,
        /// Output size WxH (default: copy the source)
        #[arg(long, value_name = "WxH")]
        size: Option<String>,
        /// Named canvas: 16x9, 9x16, 1x1, 4x5, 4x3 (default: copy the source)
        #[arg(long, value_name = "PRESET", conflicts_with = "size")]
        canvas: Option<CanvasPreset>,
        /// Output frame rate (default: copy the source)
        #[arg(long, value_name = "RATE")]
        fps: Option<String>,
        /// How clips fit the canvas (default: copy the source)
        #[arg(long, value_name = "FIT")]
        fit: Option<Fit>,
        /// Default export tier (default: copy the source)
        #[arg(long, value_enum)]
        preset: Option<QualityPreset>,
    },
    /// Set a sequence's fit mode
    Fit {
        /// Sequence id (from `nile sequence ls`)
        id: u32,
        /// Fit mode: stretch, contain, cover
        fit: Fit,
    },
    /// Set where a sequence's sound comes from
    AudioSource {
        /// Sequence id (from `nile sequence ls`)
        id: u32,
        /// Sound source: mix (embedded video audio plus audio tracks) or tracks
        source: AudioSource,
    },
    /// Set a sequence's default export tier, or drop a derived pin
    Preset {
        /// Sequence id (from `nile sequence ls`)
        id: u32,
        /// Quality tier: preview, balanced, max
        #[arg(value_enum, required_unless_present = "inherit")]
        preset: Option<QualityPreset>,
        /// Drop an explicit tier and inherit the (derived) source's choice
        #[arg(long, conflicts_with = "preset")]
        inherit: bool,
    },
    /// Regenerate a derived sequence from its current source
    Regenerate {
        /// Derived sequence id (from `nile sequence ls`)
        id: u32,
        /// Discard the target's manual edits and reset its undo history
        #[arg(long)]
        force: bool,
        /// Re-pin this default export tier while regenerating
        #[arg(long, value_enum, conflicts_with = "inherit")]
        preset: Option<QualityPreset>,
        /// Drop the recorded tier and follow the source again
        #[arg(long, conflicts_with = "preset")]
        inherit: bool,
    },
    /// Rename a sequence
    Rename {
        /// Sequence id (from `nile sequence ls`)
        id: u32,
        /// New display name
        name: String,
    },
    /// Remove a sequence, its annotations and its undo stack
    Rm {
        /// Sequence id (from `nile sequence ls`); the last sequence is refused
        id: u32,
    },
    /// Make a sequence active (edits and undo follow it)
    Use {
        /// Sequence id (from `nile sequence ls`)
        id: u32,
    },
    /// Set the active sequence's audio post (normalization and fades)
    Audio {
        /// Normalize the mix to -16 LUFS / -1.5 dBTP (on, or off)
        #[arg(long, value_name = "BOOL", num_args = 0..=1, default_missing_value = "true")]
        normalize: Option<bool>,
        /// Fade-in at the programme head, in seconds
        #[arg(long, value_name = "SECONDS", allow_hyphen_values = true)]
        fade_in: Option<String>,
        /// Fade-out at the programme tail, in seconds
        #[arg(long, value_name = "SECONDS", allow_hyphen_values = true)]
        fade_out: Option<String>,
    },
}
