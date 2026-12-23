//! Reading and parsing the configuration file.

use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use rustix::fs::{FileType, Mode, OFlags, fstat, open};

use crate::schema::Config;
use crate::source::ConfigSource;

const MAX_CONFIG_BYTES: u64 = 1024 * 1024;

/// Why a configuration was refused. [`FileError`] adds which file it is in.
/// The text holds the whole cause, so there is no `source()`.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// The file could not be read.
    #[error("cannot read: {0}")]
    Read(io::Error),
    /// The path is not a regular file.
    #[error("not a regular file")]
    NotAFile,
    /// The file is over 1 MiB.
    #[error("larger than 1 MiB")]
    TooLarge,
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

impl From<io::Error> for ConfigError {
    fn from(error: io::Error) -> ConfigError {
        ConfigError::Read(error)
    }
}

/// A configuration, and the file it was read from.
#[derive(Debug, Clone, PartialEq)]
pub struct ConfigFile {
    /// The file.
    pub path: PathBuf,
    /// What it says, over the defaults.
    pub config: Config,
}

/// Why a configuration file could not be used, and which file that is.
/// The text holds the whole cause, so there is no `source()`.
#[derive(Debug, thiserror::Error)]
#[error("{}: {error}", path.display())]
pub struct FileError {
    /// The file.
    pub path: PathBuf,
    /// What is wrong with it.
    pub error: ConfigError,
}

impl FileError {
    /// Whether the file does not exist, as opposed to being unusable.
    fn is_missing(&self) -> bool {
        matches!(&self.error, ConfigError::Read(error) if error.kind() == io::ErrorKind::NotFound)
    }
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

/// Reads and parses the file `source` leads to: the one it names, or the
/// first of its list that exists. `None` when no file of the list exists.
///
/// # Errors
///
/// [`FileError`] when a file named explicitly is missing, or the file is
/// unreadable, not a regular file, over 1 MiB, or invalid. Such a file ends
/// the search: the rest of the list is not tried.
pub fn load(source: &ConfigSource) -> Result<Option<ConfigFile>, FileError> {
    let paths = match source {
        ConfigSource::Explicit(path) => return read_config(path).map(Some),
        ConfigSource::Search(paths) => paths,
    };
    for path in paths {
        match read_config(path) {
            Err(error) if error.is_missing() => {}
            read => return read.map(Some),
        }
    }
    Ok(None)
}

fn read_config(path: &Path) -> Result<ConfigFile, FileError> {
    let read = || {
        let text = String::from_utf8(read_regular_file(path)?)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        parse(&text)
    };
    match read() {
        Ok(config) => Ok(ConfigFile {
            path: path.to_path_buf(),
            config,
        }),
        Err(error) => Err(FileError {
            path: path.to_path_buf(),
            error,
        }),
    }
}

/// Opens `path` without blocking, requires the opened object to be a regular
/// file, and reads at most 1 MiB of it. Checking the descriptor rather than
/// the path leaves no window to swap the file for a FIFO in between.
pub(crate) fn read_regular_file(path: &Path) -> Result<Vec<u8>, ConfigError> {
    let fd = open(
        path,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC | OFlags::NOCTTY,
        Mode::empty(),
    )
    .map_err(io::Error::from)?;
    let stat = fstat(&fd).map_err(io::Error::from)?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
        return Err(ConfigError::NotAFile);
    }
    let mut bytes = Vec::new();
    File::from(fd)
        .take(MAX_CONFIG_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_CONFIG_BYTES {
        return Err(ConfigError::TooLarge);
    }
    Ok(bytes)
}
