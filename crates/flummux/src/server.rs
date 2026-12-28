//! Which server a command uses, the pane of it the command runs in, and
//! connecting to it.

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use flummux_protocol::{DEFAULT_SOCKET_NAME, SocketPaths, from_env, socket_from_var};
use flummux_server::ConfigLoader;
use tokio::net::UnixStream;

use crate::{autostart, greeting};

/// Set inside every pane: the pane's id, such as `%3`.
pub(crate) const PANE_VAR: &str = "FLUMMUX_PANE";

/// A server known by its name, which is what it takes to start it.
pub(crate) struct NamedServer {
    /// The name `-L` takes.
    pub(crate) name: String,
    /// Its files.
    pub(crate) paths: SocketPaths,
}

impl NamedServer {
    /// The server called `socket_name`, as `-L` gives it, else the default
    /// one.
    ///
    /// # Errors
    ///
    /// Fails when the name cannot be used.
    pub(crate) fn new(socket_name: Option<&str>) -> anyhow::Result<NamedServer> {
        let name = socket_name.unwrap_or(DEFAULT_SOCKET_NAME);
        Ok(NamedServer {
            paths: from_env(name)?,
            name: name.to_owned(),
        })
    }
}

/// The server a command uses.
pub(crate) struct Server {
    /// Its socket.
    pub(crate) socket: PathBuf,
    /// Its name and files; `None` when only `$FLUMMUX` led to it. Such a
    /// server is never started.
    pub(crate) named: Option<NamedServer>,
    /// Whether it is the one `$FLUMMUX` names. That server ran when the pane
    /// started and may be gone since.
    pub(crate) own: bool,
}

impl Server {
    /// Decides which server to use: the one `socket_name`, the value of `-L`,
    /// names if given, else the one `server_var`, the value of `$FLUMMUX`,
    /// names, else the default one. An empty or malformed `$FLUMMUX` counts
    /// as unset.
    ///
    /// # Errors
    ///
    /// Fails when the name cannot be used.
    pub(crate) fn choose(
        socket_name: Option<&str>,
        server_var: Option<&OsStr>,
    ) -> anyhow::Result<Server> {
        let from_pane = server_var.and_then(socket_from_var);
        if let (None, Some(socket)) = (socket_name, &from_pane) {
            return Ok(Server {
                socket: socket.clone(),
                named: None,
                own: true,
            });
        }
        let named = NamedServer::new(socket_name)?;
        let socket = named.paths.socket.clone();
        Ok(Server {
            own: from_pane.as_ref() == Some(&socket),
            named: Some(named),
            socket,
        })
    }

    /// The pane that `pane_var`, the value of `$FLUMMUX_PANE`, names, when it
    /// is a pane of this server. Another server's pane ids mean nothing here.
    ///
    /// # Errors
    ///
    /// Fails when the pane would be this server's and the value is no pane id.
    pub(crate) fn pane(&self, pane_var: Option<&OsStr>) -> anyhow::Result<Option<u32>> {
        if self.own {
            pane_from_env(pane_var)
        } else {
            Ok(None)
        }
    }

    /// Connects to the server and greets it. If it is not running, starts it
    /// first, provided it has a name and `config` is given. A running server
    /// is used as it is and `config` is ignored.
    ///
    /// # Errors
    ///
    /// Fails when the server is not running and may not be started, does not
    /// start, cannot be reached or does not answer the greeting.
    pub(crate) async fn connect(
        &self,
        config: Option<&ConfigLoader>,
    ) -> anyhow::Result<UnixStream> {
        greeting::connect_and_greet(&self.socket, || self.connect_once(config)).await
    }

    async fn connect_once(&self, config: Option<&ConfigLoader>) -> anyhow::Result<UnixStream> {
        if let Some(stream) = try_connect(&self.socket).await? {
            return Ok(stream);
        }
        match (&self.named, config) {
            (Some(named), Some(config)) => autostart::start(named, config).await,
            _ => bail!("no server running on {}", self.socket.display()),
        }
    }
}

/// The number in a pane id such as `%3`.
fn pane_from_env(var: Option<&OsStr>) -> anyhow::Result<Option<u32>> {
    let Some(text) = var else {
        return Ok(None);
    };
    let id = text
        .to_str()
        .and_then(|text| text.strip_prefix('%'))
        .and_then(|digits| digits.parse().ok());
    match id {
        Some(id) => Ok(Some(id)),
        None => bail!(
            "${PANE_VAR} is {}, not a pane id like %3",
            text.to_string_lossy()
        ),
    }
}

/// Connects to the server at `socket`; `None` when there is no socket, or
/// one nobody is listening on any more.
async fn try_connect(socket: &Path) -> anyhow::Result<Option<UnixStream>> {
    match UnixStream::connect(socket).await {
        Ok(stream) => Ok(Some(stream)),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            Ok(None)
        }
        Err(e) => Err(e).context("cannot connect to the server"),
    }
}

#[cfg(test)]
mod tests {
    use flummux_protocol::server_var;

    use super::*;

    fn choose(socket_name: Option<&str>, server_var: Option<&str>) -> Server {
        Server::choose(socket_name, server_var.map(OsStr::new)).unwrap()
    }

    fn name(server: &Server) -> Option<&str> {
        server.named.as_ref().map(|named| named.name.as_str())
    }

    #[test]
    fn without_dash_l_the_panes_server_is_used_and_cannot_be_started() {
        let server = choose(None, Some("/run/f/work,9"));
        assert_eq!(server.socket, Path::new("/run/f/work"));
        assert!(server.own && server.named.is_none());
    }

    #[test]
    fn a_variable_that_names_no_server_leaves_the_default_one() {
        for value in [None, Some(""), Some("/run/f/work"), Some("/run/f/work,pid")] {
            let server = choose(None, value);
            assert_eq!(name(&server), Some("default"), "{value:?}");
            assert!(!server.own, "{value:?}");
        }
    }

    #[test]
    fn dash_l_wins_and_knows_the_panes_own_server() {
        let other = choose(Some("work"), Some("/run/f/work,9"));
        assert_eq!(name(&other), Some("work"));
        assert!(!other.own, "the same name in another directory");
        let var = server_var(&other.socket, 9);
        let own = choose(Some("work"), Some(&var));
        assert_eq!(name(&own), Some("work"));
        assert!(own.own);
    }

    #[test]
    fn the_pane_counts_only_on_its_own_server() {
        let pane = |server: &Server, id: &str| server.pane(Some(OsStr::new(id)));
        let own = choose(None, Some("/run/f/work,9"));
        assert_eq!(pane(&own, "%3").unwrap(), Some(3));
        assert_eq!(own.pane(None).unwrap(), None);
        assert!(pane(&own, "three").is_err());
        let other = choose(Some("other"), Some("/run/f/work,9"));
        assert_eq!(pane(&other, "%3").unwrap(), None);
        assert_eq!(pane(&other, "three").unwrap(), None);
    }
}
