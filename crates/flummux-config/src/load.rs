//! Reading and parsing the configuration file.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::PathBuf;

use crate::locate::ConfigSource;
use crate::schema::Config;

const MAX_CONFIG_BYTES: u64 = 1024 * 1024;

/// Why a configuration file was refused. The path variants do not print the
/// path: the caller prefixes it.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// The file could not be read.
    #[error("cannot read: {source}")]
    Read {
        /// The file.
        path: PathBuf,
        /// The underlying error.
        source: io::Error,
    },
    /// The path is not a regular file.
    #[error("not a regular file")]
    NotAFile(PathBuf),
    /// The file is over 1 MiB.
    #[error("larger than 1 MiB")]
    TooLarge(PathBuf),
    /// Invalid TOML, or a table or key the schema does not have.
    #[error("{0}")]
    Syntax(String),
    /// Well-formed TOML with a value that makes no sense.
    #[error("{at}: {message}")]
    Invalid {
        /// Table and key.
        at: String,
        /// What is wrong.
        message: String,
    },
}

/// Parses configuration text over the defaults.
///
/// # Errors
///
/// [`ConfigError::Syntax`] when the text is not valid TOML or does not fit
/// the schema.
pub fn parse(text: &str) -> Result<Config, ConfigError> {
    toml::from_str(text).map_err(|e| ConfigError::Syntax(e.to_string()))
}

/// Reads and parses the file. A missing file gives the defaults unless the
/// source is required.
///
/// # Errors
///
/// [`ConfigError`] when the file is unreadable, not a regular file, over
/// 1 MiB, or invalid.
pub fn load(source: &ConfigSource) -> Result<Config, ConfigError> {
    let path = &source.path;
    let read_err = |source| ConfigError::Read {
        path: path.clone(),
        source,
    };
    let meta = match fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound && !source.required => {
            return Ok(Config::default());
        }
        Err(e) => return Err(read_err(e)),
    };
    if !meta.is_file() {
        return Err(ConfigError::NotAFile(path.clone()));
    }
    if meta.len() > MAX_CONFIG_BYTES {
        return Err(ConfigError::TooLarge(path.clone()));
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|f| f.take(MAX_CONFIG_BYTES + 1).read_to_end(&mut bytes))
        .map_err(read_err)?;
    if bytes.len() as u64 > MAX_CONFIG_BYTES {
        return Err(ConfigError::TooLarge(path.clone()));
    }
    let text = String::from_utf8(bytes)
        .map_err(|e| read_err(io::Error::new(io::ErrorKind::InvalidData, e)))?;
    parse(&text)
}
