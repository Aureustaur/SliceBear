//! Typed error definitions for `slicebear-import`.

use thiserror::Error;

pub type Result<T> = std::result::Result<T, ImportError>;

#[derive(Debug, Error)]
pub enum ImportError {
    #[error("I/O error for {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },

    #[error("invalid archive {path}: {message}")]
    Archive { path: String, message: String },

    #[error("could not detect supported slicer or firmware format for {path}")]
    UnsupportedFormat { path: String },

    #[error("parse error in {path}: {message}")]
    Parse { path: String, message: String },

    #[error("no machine or material profiles found in the supplied inputs")]
    NothingImported,

    #[error("target file already exists: {path} (pass --overwrite to replace)")]
    AlreadyExists { path: String },

    #[error(
        "refusing to overwrite {path}: it has preset blocks ({presets}) that the imported print profiles do not reproduce, and the generated file would delete them (add the matching print profile to the source bundle, or remove the block first if losing it is intended)"
    )]
    PresetsNotReproduced { path: String, presets: String },

    #[error(
        "refusing to overwrite {path}: preset blocks ({presets}) differ from the values the imported print profiles reproduce, and the generated file would replace them (delete the block first to accept the generated values)"
    )]
    PresetValuesDiffer { path: String, presets: String },

    #[error(
        "refusing to overwrite {path}: it does not parse as a machine profile ({reason}), so the importer cannot tell which presets it holds (fix or delete the file first)"
    )]
    UnreadableMachine { path: String, reason: String },

    #[error("validation error: {0}")]
    Validation(#[from] slicebear_core::Error),
}

impl ImportError {
    pub fn io(path: impl Into<String>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }

    pub fn archive(path: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Archive {
            path: path.into(),
            message: message.into(),
        }
    }

    pub fn parse(path: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Parse {
            path: path.into(),
            message: message.into(),
        }
    }
}
