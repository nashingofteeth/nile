use clap::Subcommand;
use std::path::PathBuf;

/// Analysis-product subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum AnalysisCmd {
    /// Store a transcript for an asset and print its content hash
    Import {
        /// Asset id (from `nile media ls`)
        #[arg(long)]
        asset: u32,
        /// JSON file: { "words": [ { "text", "start", "end" } ] }
        file: PathBuf,
    },
    /// Sample an asset and run the bundled mean-luma analyzer
    Analyze {
        /// Asset id (from `nile media ls`)
        #[arg(long)]
        asset: u32,
        /// Source start (seconds or timecode; default 0)
        #[arg(long, value_name = "TIME", allow_negative_numbers = true)]
        start: Option<String>,
        /// Source window length (default: from --start to the asset's end)
        #[arg(long, value_name = "TIME", allow_negative_numbers = true)]
        duration: Option<String>,
        /// Sampling rate (default: the asset's frame rate)
        #[arg(long, value_name = "RATE")]
        fps: Option<String>,
        /// Sample width in pixels (default 64; pass with --height)
        #[arg(long)]
        width: Option<u32>,
        /// Sample height in pixels (default 36; pass with --width)
        #[arg(long)]
        height: Option<u32>,
    },
    /// Sample an asset's audio and run the bundled level analyzer
    AnalyzeAudio {
        /// Asset id (from `nile media ls`)
        #[arg(long)]
        asset: u32,
        /// Source start (seconds or timecode; default 0)
        #[arg(long, value_name = "TIME", allow_negative_numbers = true)]
        start: Option<String>,
        /// Source window length (default: from --start to the asset's end)
        #[arg(long, value_name = "TIME", allow_negative_numbers = true)]
        duration: Option<String>,
        /// RMS/peak window length in seconds (default 0.1)
        #[arg(long, value_name = "TIME", allow_negative_numbers = true)]
        window: Option<String>,
        /// Sample rate (default: the asset's audio stream, else 48000)
        #[arg(long, value_name = "RATE")]
        sample_rate: Option<u32>,
        /// Channels (default: the asset's audio stream, else 1)
        #[arg(long, value_name = "N")]
        channels: Option<u16>,
        /// Absolute analyzer executable (default: NILE_ANALYZER or the
        /// bundled level analyzer)
        #[arg(long, value_name = "FILE")]
        analyzer: Option<PathBuf>,
    },
    /// Sample an asset and run a subject detector, printing its a1-… product
    Detect {
        /// Asset id (from `nile media ls`)
        #[arg(long)]
        asset: u32,
        /// Source start (seconds or timecode; default 0)
        #[arg(long, value_name = "TIME", allow_negative_numbers = true)]
        start: Option<String>,
        /// Source window length (default: from --start to the asset's end)
        #[arg(long, value_name = "TIME", allow_negative_numbers = true)]
        duration: Option<String>,
        /// Sampling rate (default: the asset's frame rate)
        #[arg(long, value_name = "RATE")]
        fps: Option<String>,
        /// Sample width in pixels (default 64; pass with --height)
        #[arg(long)]
        width: Option<u32>,
        /// Sample height in pixels (default 36; pass with --width)
        #[arg(long)]
        height: Option<u32>,
        /// Detector class to find (repeatable; e.g. face)
        #[arg(long = "label", value_name = "NAME", required = true)]
        labels: Vec<String>,
        /// Absolute detector executable (default: NILE_ANALYZER or the
        /// bundled colour-box test detector)
        #[arg(long, value_name = "FILE")]
        analyzer: Option<PathBuf>,
        /// Lowest confidence the product retains (0..=1, default 0)
        #[arg(long, value_name = "F")]
        min_confidence: Option<f64>,
    },
}
