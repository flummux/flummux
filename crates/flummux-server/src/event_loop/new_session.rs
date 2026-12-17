//! Creating a session for a client, or finding one, and attaching the client
//! to it.

use flummux_protocol::{NewSession, ServerMessage, Size};

use super::request::{human, reply};
use crate::command::{Command, CommandError, Outcome};
use crate::model::ClientId;
use crate::state::{StartReply, State};

impl State {
    /// Finds the session to reuse, if asked to, or creates one, and attaches
    /// the client to it, if asked to. All of it happens in the handling of
    /// this one message, so no other client can create or end the session
    /// between the search and what follows from it. One of three things
    /// comes of it:
    ///
    /// - When attaching, the reply is `Attached`, at once, whether the
    ///   session was found or created. A created one starts at the client's
    ///   `size`.
    /// - A session found without attaching is left as it is, and the reply is
    ///   `SessionCreated`, at once.
    /// - For a session created without attaching, at `default-size`, the
    ///   client is owed `SessionCreated`, or the error, once the session's
    ///   first pane has started or failed to.
    ///
    /// # Errors
    ///
    /// The [`CommandError`] of creating the session or of attaching to it.
    pub(super) fn new_session_request(
        &mut self,
        client: ClientId,
        asked: NewSession,
    ) -> Result<Option<ServerMessage>, CommandError> {
        let size = Size::new(asked.size.cols, asked.size.rows);
        if asked.reuse
            && let Some(found) = self.session_to_reuse(asked.name.as_deref())
        {
            let (id, name) = (found.id, found.name.clone());
            if asked.attach {
                return self.attach_request(client, Some(id.to_string()), size);
            }
            return Ok(Some(ServerMessage::SessionCreated { name }));
        }
        let cmd = Command::NewSession {
            name: asked.name,
            command: asked.command,
            cwd: asked.cwd,
            size: if asked.attach {
                size
            } else {
                self.default_size()
            },
        };
        let outcome = self.dispatch(&human(client), cmd)?;
        let Outcome::SessionCreated {
            session,
            name,
            pane,
        } = outcome
        else {
            return Ok(reply(outcome));
        };
        if !asked.attach {
            self.owe_start_reply(pane, client, StartReply::SessionCreated { name });
            return Ok(None);
        }
        self.attach_request(client, Some(session.to_string()), size)
    }
}
