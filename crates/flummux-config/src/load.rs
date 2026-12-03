//! Reading and parsing the configuration file.

use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use rustix::fs::{FileType, Mode, OFlags, fstat, open};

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
    let bytes = match read_regular_file(&source.path) {
        Ok(bytes) => bytes,
        Err(ConfigError::Read { source: e, .. })
            if e.kind() == io::ErrorKind::NotFound && !source.required =>
        {
            return Ok(Config::default());
        }
        Err(e) => return Err(e),
    };
    let text = String::from_utf8(bytes).map_err(|e| ConfigError::Read {
        path: source.path.clone(),
        source: io::Error::new(io::ErrorKind::InvalidData, e),
    })?;
    parse(&text)
}

/// Opens `path` without blocking, requires the opened object to be a regular
/// file, and reads at most 1 MiB of it. Checking the descriptor rather than
/// the path leaves no window to swap the file for a FIFO in between.
pub(crate) fn read_regular_file(path: &Path) -> Result<Vec<u8>, ConfigError> {
    let read_err = |source: io::Error| ConfigError::Read {
        path: path.to_path_buf(),
        source,
    };
    let fd = open(
        path,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC | OFlags::NOCTTY,
        Mode::empty(),
    )
    .map_err(|e| read_err(e.into()))?;
    let stat = fstat(&fd).map_err(|e| read_err(e.into()))?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
        return Err(ConfigError::NotAFile(path.to_path_buf()));
    }
    let mut bytes = Vec::new();
    File::from(fd)
        .take(MAX_CONFIG_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(read_err)?;
    if bytes.len() as u64 > MAX_CONFIG_BYTES {
        return Err(ConfigError::TooLarge(path.to_path_buf()));
    }
    Ok(bytes)
}
