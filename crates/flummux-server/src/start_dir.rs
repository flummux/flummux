//! Which directory a pane's process starts in.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use flummux_protocol::excerpt;

use crate::pty::SpawnError;

/// The longest path an error quotes whole, in characters: longer than any
/// path macOS accepts.
const MAX_QUOTED_CHARS: usize = 1024;

/// Where a pane's process is to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartDir {
    /// Named for this start: one that cannot be used fails it.
    Named(PathBuf),
    /// Remembered, if there is one: one that cannot be used gives way to
    /// the home directory, then `/`.
    Remembered(Option<PathBuf>),
}

impl StartDir {
    /// The directory `named` for a start, else the one `remembered`.
    pub(crate) fn new(named: Option<PathBuf>, remembered: Option<PathBuf>) -> StartDir {
        named.map_or(StartDir::Remembered(remembered), StartDir::Named)
    }

    /// The directory asked for, whether or not it can be used.
    pub(crate) fn path(&self) -> Option<&Path> {
        match self {
            StartDir::Named(dir) => Some(dir),
            StartDir::Remembered(dir) => dir.as_deref(),
        }
    }

    /// Like [`StartDir::path`], by value.
    pub(crate) fn into_path(self) -> Option<PathBuf> {
        match self {
            StartDir::Named(dir) => Some(dir),
            StartDir::Remembered(dir) => dir,
        }
    }

    /// The directory to start in, spelled as it was given: a named one
    /// itself, or the first of a remembered one, `home` and `/` that can be
    /// used.
    ///
    /// May block: only for a blocking thread.
    ///
    /// # Errors
    ///
    /// [`SpawnError::Directory`] when a named directory cannot be used.
    pub(crate) fn resolve(&self, home: Option<&Path>) -> Result<PathBuf, SpawnError> {
        let remembered = match self {
            StartDir::Named(dir) => return check(dir).map(|()| dir.clone()),
            StartDir::Remembered(dir) => dir.as_deref(),
        };
        for dir in [remembered, home].into_iter().flatten() {
            match enter(dir) {
                Ok(()) => return Ok(dir.to_owned()),
                Err(err) => {
                    let dir = quoted(dir);
                    tracing::warn!("a pane cannot start in {dir}: {err}; it starts elsewhere");
                }
            }
        }
        Ok(PathBuf::from("/"))
    }
}

/// Checks that a process can start in `dir`: an absolute path to a directory
/// the server may enter.
///
/// May block: only for a blocking thread.
///
/// # Errors
///
/// [`SpawnError::Directory`] when it cannot.
pub(crate) fn check(dir: &Path) -> Result<(), SpawnError> {
    enter(dir).map_err(|source| SpawnError::Directory {
        dir: dir.to_owned(),
        source,
    })
}

/// Fails when `dir` is relative, or as `chdir` to it would: the `.` after it
/// is only found in a directory that may be entered.
fn enter(dir: &Path) -> io::Result<()> {
    if !dir.is_absolute() {
        let relative = "not an absolute path";
        return Err(io::Error::new(io::ErrorKind::InvalidInput, relative));
    }
    fs::metadata(dir.join(".")).map(drop)
}

/// `dir` as an error quotes it: escaped, and cut when it is longer than any
/// usable path.
pub(crate) fn quoted(dir: &Path) -> String {
    let path = dir.to_string_lossy();
    if path.chars().nth(MAX_QUOTED_CHARS).is_some() {
        format!("{:?}", excerpt(&path))
    } else {
        format!("{path:?}")
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::io::ErrorKind;
    use std::os::unix::fs::symlink;

    use tempfile::{TempDir, tempdir};

    use super::*;

    /// A path in `dir` that was never made.
    fn gone(dir: &TempDir) -> PathBuf {
        dir.path().join("gone")
    }

    /// An empty file in `dir`.
    fn file(dir: &TempDir) -> PathBuf {
        let file = dir.path().join("file");
        fs::write(&file, "").unwrap();
        file
    }

    /// The error of a start named in `dir`, though the home directory can
    /// be used, and the kind of its cause.
    fn refused(dir: &Path) -> (String, ErrorKind) {
        let home = tempdir().unwrap();
        let named = StartDir::Named(dir.to_owned());
        match named.resolve(Some(home.path())) {
            Err(error @ SpawnError::Directory { .. }) => {
                let cause = error.source().and_then(|e| e.downcast_ref::<io::Error>());
                (error.to_string(), cause.unwrap().kind())
            }
            other => panic!("{dir:?} was not refused: {other:?}"),
        }
    }

    #[test]
    fn a_usable_directory_is_used_as_it_was_given() {
        let dir = tempdir().unwrap();
        let target = dir.path().join("target");
        fs::create_dir(&target).unwrap();
        let link = dir.path().join("link");
        symlink(&target, &link).unwrap();
        for start in [
            StartDir::Named(link.clone()),
            StartDir::Remembered(Some(link.clone())),
        ] {
            assert_eq!(start.resolve(None).unwrap(), link, "{start:?}");
        }
    }

    #[test]
    fn a_remembered_directory_that_cannot_be_used_gives_way_to_home() {
        let dir = tempdir().unwrap();
        let home = tempdir().unwrap();
        let unusable = [
            Some(gone(&dir)),
            Some(file(&dir)),
            Some("relative".into()),
            None,
        ];
        for remembered in unusable {
            let start = StartDir::Remembered(remembered);
            let used = start.resolve(Some(home.path())).unwrap();
            assert_eq!(used, home.path(), "{start:?}");
        }
    }

    #[test]
    fn without_a_usable_home_a_pane_starts_in_the_root() {
        let dir = tempdir().unwrap();
        let gone = gone(&dir);
        for home in [None, Some(""), Some("rel"), gone.to_str()] {
            let used = StartDir::Remembered(None).resolve(home.map(Path::new));
            assert_eq!(used.unwrap(), Path::new("/"), "home {home:?}");
        }
    }

    #[test]
    fn a_named_directory_that_cannot_be_used_is_an_error() {
        let dir = tempdir().unwrap();
        let missing = gone(&dir);
        let text = format!("cannot use the directory {missing:?}");
        assert_eq!(refused(&missing), (text, ErrorKind::NotFound));
        assert_eq!(refused(&file(&dir)).1, ErrorKind::NotADirectory);
        assert_eq!(refused(Path::new("rel")).1, ErrorKind::InvalidInput);
    }

    #[test]
    fn the_error_quotes_a_path_escaped_and_bounded() {
        let (escape, _) = refused(Path::new("/a\x1b[2J"));
        assert_eq!(escape, r#"cannot use the directory "/a\u{1b}[2J""#);
        let long = format!("/{}", "a".repeat(1024 * 1024));
        let (text, _) = refused(Path::new(&long));
        assert!(text.len() < 512, "{} bytes", text.len());
    }
}
