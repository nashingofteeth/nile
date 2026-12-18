//! A validated 1-based track number for user-facing edit boundaries.

use std::num::NonZeroUsize;

/// A 1-based track number as typed by a user (`--track 1`, `:track mute 1`).
///
/// The newtype makes zero unrepresentable at the parse/CLI boundary; the
/// model's internal index is obtained explicitly with [`TrackNo::index`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TrackNo(NonZeroUsize);

impl TrackNo {
    /// A track number if `one_based` is non-zero.
    pub fn new(one_based: usize) -> Option<Self> {
        NonZeroUsize::new(one_based).map(Self)
    }

    /// Parse a 1-based track number with the user-facing refusal message.
    pub fn from_one_based(one_based: usize, what: &str) -> Result<Self, String> {
        Self::new(one_based).ok_or_else(|| format!("{what} is 1-based, got {one_based}"))
    }

    /// Convert a 0-based model index to its 1-based track number.
    pub fn from_index(index: usize) -> Option<Self> {
        index.checked_add(1).and_then(Self::new)
    }

    /// The 1-based number as printed to users.
    pub fn get(self) -> usize {
        self.0.get()
    }

    /// The 0-based index used by model and action paths.
    pub fn index(self) -> usize {
        self.0.get() - 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn track_no_refuses_zero_and_round_trips_one_based() {
        assert_eq!(TrackNo::new(0), None);
        assert!(
            TrackNo::from_one_based(0, "--track")
                .unwrap_err()
                .contains("1-based")
        );
        let first = TrackNo::new(1).expect("track 1");
        assert_eq!(first.get(), 1);
        assert_eq!(first.index(), 0);
        assert_eq!(TrackNo::from_index(0), Some(first));
        assert_eq!(TrackNo::new(3).unwrap().index(), 2);
        assert_eq!(TrackNo::from_index(usize::MAX), None);
    }
}
