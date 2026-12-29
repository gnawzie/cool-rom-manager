//! Error types.
//!
//! Libraries use `thiserror`; frontends convert to `anyhow` at the edge.

use std::path::PathBuf;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A DAT could not be read, sniffed, or parsed.
    #[error("DAT {}: {reason}", display_path(path))]
    Dat {
        path: Option<PathBuf>,
        reason: String,
    },

    /// DAT content was structurally valid but semantically unusable
    /// (no games, duplicate release names, broken parent links, …).
    #[error("DAT {path:?} is not usable: {reason}")]
    DatInvalid {
        path: Option<PathBuf>,
        reason: String,
    },

    /// Configuration is missing, malformed, or refers to something absent.
    #[error("config: {reason}")]
    Config { reason: String },

    /// A feature exists in the design but is not implemented yet.
    ///
    /// Stubs return this rather than panicking, so an unimplemented command
    /// degrades to a clear message and a non-zero exit instead of a crash.
    #[error("not implemented yet: {feature}")]
    NotImplemented { feature: String },

    /// Underlying I/O failure (with the path that caused it, when known).
    #[error("io: {reason}")]
    Io { reason: String },

    /// An operation would violate a safety rule (SR-*). Callers must not
    /// reinterpret these as ordinary failures and retry.
    #[error("refused ({rule}): {reason}")]
    Refused { rule: String, reason: String },
}

fn display_path(path: &Option<PathBuf>) -> String {
    path.as_deref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "<memory>".into())
}

impl Error {
    pub fn dat(reason: impl Into<String>) -> Self {
        Error::Dat {
            path: None,
            reason: reason.into(),
        }
    }

    /// Wrap an I/O error with context about where it happened.
    pub fn io(what: impl Into<String>, e: std::io::Error) -> Self {
        Error::Io {
            reason: format!("{}: {e}", what.into()),
        }
    }

    pub fn not_implemented(feature: impl Into<String>) -> Self {
        Error::NotImplemented {
            feature: feature.into(),
        }
    }

    /// SR-* refusal helper, e.g. `Error::refused("SR-7", "destination escapes library")`.
    pub fn refused(rule: impl Into<String>, reason: impl Into<String>) -> Self {
        Error::Refused {
            rule: rule.into(),
            reason: reason.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_actionable() {
        let e = Error::dat("unexpected token at line 12");
        assert_eq!(e.to_string(), "DAT <memory>: unexpected token at line 12");
        let e = Error::Dat {
            path: Some("/dats/snes.dat".into()),
            reason: "bad".into(),
        };
        assert_eq!(e.to_string(), "DAT /dats/snes.dat: bad");
        assert!(Error::not_implemented("crm scan")
            .to_string()
            .contains("crm scan"));
    }
}
