//! Creating a session for a client, or finding one, and attaching the client
//! to it.

use flummux_protocol::{NewSession, ServerMessage, Size};

use super::request::{human, reply};
use crate::command::{Command, CommandError, Outcome};
use crate::format::{Format, Scope};
use crate::model::{ClientId, PaneId, Session, SessionId};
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
    /// The format of `asked.print` is parsed before anything else: one that
    /// does not parse is answered with an `Error`, and nothing is created or
    /// attached to. Without attaching, its line goes out in
    /// `SessionCreated`. When attaching to a session just created, the line
    /// is shown on the client's bottom row, as `display-message` would show
    /// it, once the session's first pane has started. Attaching does not wait
    /// for that. No line shows if the start fails, or if the client is not
    /// attached to the session by then, or if the configuration's start
    /// warnings were waiting for this client: they are shown instead. A line
    /// that cannot be made is shown as the error, and the client stays
    /// attached. A session that was found shows no line.
    ///
    /// # Errors
    ///
    /// The [`CommandError`] of creating the session, of attaching to it, or
    /// of making the line of one that was found.
    pub(super) fn new_session_request(
        &mut self,
        client: ClientId,
        asked: NewSession,
    ) -> Result<Option<ServerMessage>, CommandError> {
        let parse = |text: &String| Format::parse(text, Scope::Pane, "new-session");
        let print = match asked.print.as_ref().map(parse).transpose() {
            Ok(print) => print,
            Err(err) => {
                return Ok(Some(ServerMessage::Error {
                    message: err.to_string(),
                }));
            }
        };
        let size = Size::new(asked.size.cols, asked.size.rows);
        if asked.reuse
            && let Some(found) = self.session_to_reuse(asked.name.as_deref())
        {
            let id = found.id;
            if asked.attach {
                return self.attach_request(client, Some(id.to_string()), size);
            }
            return self.describe_found(found, print.as_ref()).map(Some);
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
            let reply = StartReply::SessionCreated {
                session,
                name,
                print,
            };
            self.owe_start_reply(pane, client, reply);
            return Ok(None);
        }
        let shown = print.map(|print| StartReply::SessionShown {
            session,
            name,
            print,
        });
        self.attach_created(client, session, size, pane, shown)
    }

    /// Attaches `client` to the session just created, `session`, and owes it
    /// `shown`, the line of `new -P`, if one was asked for, once `pane`, the
    /// session's first, has started. No line is owed when start warnings
    /// were held for the client: attaching shows those, and the line would
    /// replace them.
    fn attach_created(
        &mut self,
        client: ClientId,
        session: SessionId,
        size: Size,
        pane: PaneId,
        shown: Option<StartReply>,
    ) -> Result<Option<ServerMessage>, CommandError> {
        let warned = self.holds_start_warnings();
        let attached = self.attach_request(client, Some(session.to_string()), size)?;
        match shown {
            Some(_) if warned => {
                tracing::debug!(%client, "line of new -P not shown: start warnings are");
            }
            Some(line) => self.owe_start_reply(pane, client, line),
            None => {}
        }
        Ok(attached)
    }

    /// The `SessionCreated` for `session`, which was already there, with the
    /// line `print` makes of its active window's active pane.
    ///
    /// # Errors
    ///
    /// [`CommandError::WindowNotFound`] if the session has no active window,
    /// and the errors of [`State::pane_line`].
    fn describe_found(
        &self,
        session: &Session,
        print: Option<&Format>,
    ) -> Result<ServerMessage, CommandError> {
        let output = match print {
            Some(format) => {
                let window = session
                    .active_window()
                    .ok_or(CommandError::WindowNotFound(session.active))?;
                self.pane_line(window.active, format)?
            }
            None => String::new(),
        };
        Ok(ServerMessage::SessionCreated {
            name: session.name.clone(),
            output,
        })
    }
}
