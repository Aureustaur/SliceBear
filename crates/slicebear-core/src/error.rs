//! Error type shared by every SliceBear stage.

use thiserror::Error;

/// Every failure is reported with enough context to identify the offending input.
#[derive(Debug, Error)]
pub enum Error {
    #[error("{path}: {message}")]
    Io { path: String, message: String },

    #[error("failed to parse {path}: {message}")]
    Parse { path: String, message: String },

    #[error("invalid configuration: {0}")]
    Config(String),

    #[error("invalid mesh: {0}")]
    Mesh(String),

    #[error("machine envelope violation: {0}")]
    Bounds(String),

    #[error("slicing failed: {0}")]
    Slice(String),

    #[error("dispatch failed: {0}")]
    Dispatch(String),
}

impl Error {
    pub fn io(path: impl std::fmt::Display, err: std::io::Error) -> Self {
        Error::Io {
            path: path.to_string(),
            message: err.to_string(),
        }
    }

    pub fn parse(path: impl std::fmt::Display, message: impl std::fmt::Display) -> Self {
        Error::Parse {
            path: path.to_string(),
            message: message.to_string(),
        }
    }

    pub fn config(message: impl Into<String>) -> Self {
        Error::Config(message.into())
    }

    pub fn mesh(message: impl Into<String>) -> Self {
        Error::Mesh(message.into())
    }

    pub fn bounds(message: impl Into<String>) -> Self {
        Error::Bounds(message.into())
    }

    pub fn slice(message: impl Into<String>) -> Self {
        Error::Slice(message.into())
    }

    pub fn dispatch(message: impl Into<String>) -> Self {
        Error::Dispatch(message.into())
    }

    /// Re-label a configuration error with where the value came from (a material block,
    /// say), so the reader is pointed at the key they actually wrote.
    pub fn with_config_prefix(self, prefix: &str) -> Self {
        match self {
            Error::Config(message) => Error::Config(format!("{prefix}: {message}")),
            other => other,
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;
