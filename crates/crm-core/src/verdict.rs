//! Verdicts: what matching concluded about a candidate (docs/02-architecture.md).
//!
//! Verdicts are *observations*, never mutations. The planning stage turns them
//! into actions; only a plan can touch files.

use crate::dat::ReleaseId;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Matches the system's primary DAT (No-Intro/Redump/…).
    /// `via` records which group made the call, for have/missing reports.
    Have {
        release: ReleaseId,
        via: crate::dat::DatGroup,
    },
    /// Matches only the legacy (GoodTools) tier for this system — the
    /// prototypes, hacks, bad dumps and translations the modern DAT rejects.
    GoodtoolsOnly { release: ReleaseId },
    /// Matched, but flagged `[b]` / known-bad by the DAT.
    BadDump { release: ReleaseId },
    /// Matched a DAT belonging to a *different* system than the source's
    /// assignment (misfiled import — FR-SRC-1 strict assignment).
    Misplaced {
        release: ReleaseId,
        found_in: String,
    },
    /// Nothing matched. Report-only: never an error, never a delete.
    Unknown,
    /// Same bytes already present in the library (duplicate).
    Duplicate { of: ReleaseId },
}

impl Verdict {
    /// Verdicts that mean "the modern DAT knows this game" — i.e. the ones that
    /// count toward have/missing and satisfy merge/1G1R selection.
    pub fn is_have(&self) -> bool {
        matches!(self, Verdict::Have { .. } | Verdict::BadDump { .. })
    }

    /// Verdicts a good-tools leftovers folder would accept (FR-LEGACY-1).
    pub fn is_legacy_candidate(&self) -> bool {
        matches!(
            self,
            Verdict::GoodtoolsOnly { .. } | Verdict::BadDump { .. }
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classification_matches_the_design() {
        assert!(Verdict::Have {
            release: ReleaseId(0),
            via: crate::dat::DatGroup::NoIntro
        }
        .is_have());
        assert!(Verdict::BadDump {
            release: ReleaseId(0)
        }
        .is_have());
        assert!(!Verdict::GoodtoolsOnly {
            release: ReleaseId(0)
        }
        .is_have());
        assert!(!Verdict::Unknown.is_have());
        assert!(Verdict::GoodtoolsOnly {
            release: ReleaseId(0)
        }
        .is_legacy_candidate());
        assert!(Verdict::BadDump {
            release: ReleaseId(0)
        }
        .is_legacy_candidate());
        assert!(!Verdict::Misplaced {
            release: ReleaseId(0),
            found_in: "snes".into()
        }
        .is_legacy_candidate());
    }
}
