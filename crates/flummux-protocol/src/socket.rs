//! Where a flummux server's socket, lock and log files live, and the variable
//! that tells the programs in a pane which server is theirs.
//!
//! The socket's directory permissions are the authentication boundary (the
//! same model tmux uses), so the directory is created private and verified
//! before use.

use std::ffi::OsStr;
use std::fs::DirBuilder;
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};

/// Name used when the user does not pick one.
pub const DEFAULT_SOCKET_NAME: &str = "default";

/// The environment variable set inside every pane, which names the pane's
/// server: [`server_var`] writes its value, [`socket_from_var`] reads it.
pub const SERVER_VAR: &str = "FLUMMUX";

/// Longest socket path in bytes. `sun_path` holds 104 bytes on macOS and 108
/// on Linux, including the terminating NUL; the smaller limit is used on both
/// so a path that works on one platform works on the other.
const MAX_SOCKET_PATH: usize = 103;

/// Files belonging to one named server, all inside one private directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SocketPaths {
    /// The private directory holding every other path.
    pub dir: PathBuf,
    /// The Unix socket clients connect to.
    pub socket: PathBuf,
    /// Lock file that makes server start-up exclusive.
    pub lock: PathBuf,
    /// Server log file.
    pub log: PathBuf,
}

/// Why socket paths could not be resolved or the directory trusted.
#[derive(Debug, thiserror::Error)]
pub enum SocketError {
    /// The socket name is empty, too long or could escape the directory.
    #[error("invalid socket name {0:?}")]
    InvalidName(String),
    /// The socket's full path does not fit in a Unix socket address.
    #[error("socket path {} is {len} bytes; at most {MAX_SOCKET_PATH} fit", .path.display())]
    PathTooLong {
        /// The path that is too long.
        path: PathBuf,
        /// Its length in bytes.
        len: usize,
    },
    /// The directory could not be created or examined.
    #[error("cannot use the socket directory {}", .path.display())]
    Io {
        /// The directory.
        path: PathBuf,
        /// What the operating system reported.
        source: io::Error,
    },
    /// The path exists but is not a directory.
    #[error("{0} is not a directory")]
    NotADirectory(PathBuf),
    /// The directory belongs to another user.
    #[error("{0} is not owned by the current user")]
    WrongOwner(PathBuf),
    /// Group or other users have access to the directory.
    #[error("{} is too permissive (mode {mode:o})", .path.display())]
    TooPermissive {
        /// The offending directory.
        path: PathBuf,
        /// Its permission bits.
        mode: u32,
    },
}

/// Resolves the paths for server `name` from explicit inputs.
///
/// # Errors
/// [`SocketError::InvalidName`] if `name` is unusable, or
/// [`SocketError::PathTooLong`] if the resulting socket path cannot be bound.
pub fn resolve(
    name: &str,
    xdg_runtime_dir: Option<&OsStr>,
    tmpdir: Option<&OsStr>,
    uid: u32,
) -> Result<SocketPaths, SocketError> {
    validate_name(name)?;
    let dir = match xdg_runtime_dir.filter(|v| !v.is_empty()) {
        Some(xdg) => Path::new(xdg).join("flummux"),
        None => Path::new(
            tmpdir
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| OsStr::new("/tmp")),
        )
        .join(format!("flummux-{uid}")),
    };
    let socket = dir.join(name);
    let len = socket.as_os_str().len();
    if len > MAX_SOCKET_PATH {
        return Err(SocketError::PathTooLong { path: socket, len });
    }
    Ok(SocketPaths {
        socket,
        lock: dir.join(format!("{name}.lock")),
        log: dir.join(format!("{name}.log")),
        dir,
    })
}

/// Resolves the paths for server `name` from the process environment.
///
/// # Errors
/// [`SocketError::InvalidName`] if `name` is unusable, or
/// [`SocketError::PathTooLong`] if the resulting socket path cannot be bound.
pub fn from_env(name: &str) -> Result<SocketPaths, SocketError> {
    resolve(
        name,
        std::env::var_os("XDG_RUNTIME_DIR").as_deref(),
        std::env::var_os("TMPDIR").as_deref(),
        rustix::process::getuid().as_raw(),
    )
}

/// The value of [`SERVER_VAR`] in the panes of the server that listens on
/// `socket` and runs as process `pid`: `<socket>,<pid>`.
#[must_use]
pub fn server_var(socket: &Path, pid: u32) -> String {
    format!("{},{pid}", socket.display())
}

/// The socket that `value`, a value of [`SERVER_VAR`], names, or `None` when
/// it is empty or malformed.
#[must_use]
pub fn socket_from_var(value: &OsStr) -> Option<PathBuf> {
    let (socket, pid) = value.to_str()?.rsplit_once(',')?;
    pid.parse::<u32>().ok()?;
    (!socket.is_empty()).then(|| PathBuf::from(socket))
}

/// Creates `dir` privately, or verifies that an existing one is safe to use.
///
/// # Errors
/// Any [`SocketError`] describing why the directory cannot be trusted.
pub fn ensure_private_dir(dir: &Path, uid: u32) -> Result<(), SocketError> {
    let unusable = |source| SocketError::Io {
        path: dir.to_path_buf(),
        source,
    };
    match DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => return Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(unusable(e)),
    }
    // `symlink_metadata` so a symlink planted in a shared /tmp is rejected
    // rather than followed to a directory the attacker controls.
    let meta = std::fs::symlink_metadata(dir).map_err(unusable)?;
    if !meta.is_dir() {
        return Err(SocketError::NotADirectory(dir.to_path_buf()));
    }
    if meta.uid() != uid {
        return Err(SocketError::WrongOwner(dir.to_path_buf()));
    }
    let mode = meta.mode() & 0o777;
    if mode & 0o077 != 0 {
        return Err(SocketError::TooPermissive {
            path: dir.to_path_buf(),
            mode,
        });
    }
    Ok(())
}

/// Rejects names that are empty, overlong or could leave the directory.
///
/// Names ending in `.lock` or `.log` are also rejected: the lock and log
/// files are `<name>.lock` and `<name>.log`, so a server called `foo.lock`
/// would put its socket on top of server `foo`'s lock file.
fn validate_name(name: &str) -> Result<(), SocketError> {
    if name.is_empty()
        || name.len() > 64
        || name.contains('/')
        || name == "."
        || name == ".."
        || Path::new(name).extension().is_some_and(|ext| {
            // Case-insensitive: macOS filesystems are, so `foo.LOCK` collides
            // too.
            ext.eq_ignore_ascii_case("lock") || ext.eq_ignore_ascii_case("log")
        })
    {
        return Err(SocketError::InvalidName(name.to_owned()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;

    fn os(s: &str) -> &OsStr {
        OsStr::from_bytes(s.as_bytes())
    }

    fn me() -> u32 {
        rustix::process::getuid().as_raw()
    }

    #[test]
    fn prefers_xdg_runtime_dir() {
        let p = resolve("default", Some(os("/run/user/1")), Some(os("/x")), 501).unwrap();
        assert_eq!(p.dir, Path::new("/run/user/1/flummux"));
    }

    #[test]
    fn falls_back_to_tmpdir_with_uid() {
        let p = resolve("default", None, Some(os("/x")), 501).unwrap();
        assert_eq!(p.dir, Path::new("/x/flummux-501"));
        let p = resolve("default", None, None, 501).unwrap();
        assert_eq!(p.dir, Path::new("/tmp/flummux-501"));
    }

    #[test]
    fn empty_xdg_is_ignored() {
        let p = resolve("default", Some(os("")), Some(os("/x")), 501).unwrap();
        assert_eq!(p.dir, Path::new("/x/flummux-501"));
    }

    #[test]
    fn empty_tmpdir_falls_back_to_tmp() {
        let p = resolve("default", None, Some(os("")), 501).unwrap();
        assert_eq!(p.dir, Path::new("/tmp/flummux-501"));
    }

    #[test]
    fn rejects_names_colliding_with_lock_and_log_files() {
        for bad in ["foo.lock", "foo.log"] {
            assert!(
                matches!(
                    resolve(bad, None, None, 1),
                    Err(SocketError::InvalidName(_))
                ),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn rejects_bad_names() {
        let long = "a".repeat(65);
        for bad in ["", "a/b", ".", "..", long.as_str()] {
            assert!(
                matches!(
                    resolve(bad, None, None, 1),
                    Err(SocketError::InvalidName(_))
                ),
                "{bad:?}"
            );
        }
        assert!(resolve(&"a".repeat(64), None, None, 1).is_ok());
    }

    #[test]
    fn rejects_socket_paths_longer_than_sun_path() {
        let base = "/".to_owned() + &"d".repeat(60);
        let err = resolve(&"n".repeat(64), Some(os(&base)), None, 1).unwrap_err();
        assert!(matches!(err, SocketError::PathTooLong { .. }), "{err:?}");
        let room = MAX_SOCKET_PATH - base.len() - "/flummux/".len();
        let at_limit = "n".repeat(room);
        assert!(resolve(&at_limit, Some(os(&base)), None, 1).is_ok());
        let over_limit = "n".repeat(room + 1);
        assert!(resolve(&over_limit, Some(os(&base)), None, 1).is_err());
    }

    #[test]
    fn paths_share_dir() {
        let p = resolve("work", None, Some(os("/x")), 7).unwrap();
        for f in [&p.socket, &p.lock, &p.log] {
            assert_eq!(f.parent(), Some(p.dir.as_path()));
        }
        assert_eq!(p.socket.file_name(), Some(os("work")));
        assert_eq!(p.lock.file_name(), Some(os("work.lock")));
        assert_eq!(p.log.file_name(), Some(os("work.log")));
    }

    #[test]
    fn the_server_variable_names_a_socket_and_a_process() {
        let value = server_var(Path::new("/odd,name/default"), 7);
        assert_eq!(value, "/odd,name/default,7");
        assert_eq!(
            socket_from_var(os(&value)),
            Some("/odd,name/default".into())
        );
    }

    #[test]
    fn a_malformed_server_variable_names_no_socket() {
        for value in [
            "",
            ",",
            ",4242",
            "/run/flummux/default",
            "/run/flummux/default,pid",
        ] {
            assert_eq!(socket_from_var(os(value)), None, "{value:?}");
        }
    }

    fn tempdir_with_mode(mode: u32) -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::set_permissions(tmp.path(), std::fs::Permissions::from_mode(mode)).unwrap();
        tmp
    }

    #[test]
    fn creates_dir_with_0700() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("flummux");
        ensure_private_dir(&dir, me()).unwrap();
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        ensure_private_dir(&dir, me()).unwrap();
    }

    #[test]
    fn rejects_group_readable_dir() {
        let tmp = tempdir_with_mode(0o750);
        let err = ensure_private_dir(tmp.path(), me()).unwrap_err();
        assert!(
            matches!(err, SocketError::TooPermissive { mode: 0o750, .. }),
            "{err:?}"
        );
    }

    #[test]
    fn rejects_wrong_owner_and_non_directory() {
        let tmp = tempdir_with_mode(0o700);
        let err = ensure_private_dir(tmp.path(), me().wrapping_add(1)).unwrap_err();
        assert!(matches!(err, SocketError::WrongOwner(_)), "{err:?}");
        let file = tmp.path().join("f");
        std::fs::write(&file, b"").unwrap();
        let err = ensure_private_dir(&file, me()).unwrap_err();
        assert!(matches!(err, SocketError::NotADirectory(_)), "{err:?}");
    }
}
