//! Creating a session for a client, or finding one, and attaching the client
//! to it.

use flummux_protocol::{HostTerminal, NewSession, ServerMessage};

use super::request::{human, reply};
use crate::command::{Command, CommandError, Outcome};
use crate::format::{Format, Scope};
use crate::model::{ClientId, PaneId, SessionId};
use crate::start_dir::StartDir;
use crate::state::{StartReply, State};

impl State {
    /// Finds the session to reuse, if asked to, or creates one, and attaches
    /// the client to it, if asked to. All of it happens in the handling of
    /// this one message, so no other client can create or end the session
    /// between the search and what follows from it. One of three things
    /// comes of it:
    ///
    /// - When attaching, the reply is `Attached`, at once, whether the
    ///   session was found or created. A created one starts at the size of
    ///   the client's terminal.
    /// - A session found without attaching is left as it is, and the reply is
    ///   `SessionCreated`, at once, unless the session's first process is
    ///   still starting: then the client is owed it once that start settles,
    ///   with the session as it is then, or an error: the one `new -d` gets
    ///   if the process did not start, or that the session is gone.
    /// - For a session created without attaching, at `default-size`, the
    ///   client is owed `SessionCreated`, or the error, once the session's
    ///   first pane has started or failed to.
    ///
    /// The format of `asked.print` is parsed before anything else: one that
    /// does not parse is answered with an `Error`, and nothing is created or
    /// attached to. Without attaching, its line goes out in
    /// `SessionCreated`. When attaching to a session just created, the line
    /// is shown on the client's screen, as `display-message` would show it,
    /// once the session's first pane has started. Attaching does not wait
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
        self.set_environment(client, asked.environment);
        if asked.reuse
            && let Some(found) = self.session_to_reuse(asked.name.as_deref())
        {
            let id = found.id;
            if let Some(terminal) = asked.attach {
                return self.attach_request(client, Some(id.to_string()), terminal);
            }
            let (name, starting) = (found.name.clone(), found.first_start());
            return self.answer_found(client, id, name, starting, print);
        }
        let cmd = Command::NewSession {
            name: asked.name,
            command: asked.command,
            cwd: StartDir::Remembered(asked.cwd),
            size: asked
                .attach
                .map_or_else(|| self.default_size(), |terminal| terminal.size),
        };
        let outcome = self.dispatch(&human(client), cmd)?;
        let Outcome::SessionCreated {
            session,
            name,
            pane,
            ..
        } = outcome
        else {
            return Ok(reply(outcome));
        };
        let Some(terminal) = asked.attach else {
            let reply = StartReply::SessionCreated {
                session,
                name,
                print,
            };
            self.owe_start_reply(pane, client, reply);
            return Ok(None);
        };
        let shown = print.map(|print| StartReply::SessionShown {
            session,
            name,
            print,
        });
        self.attach_created(client, session, terminal, pane, shown)
    }

    /// Attaches `client` to the session just created, `session`, and owes it
    /// `shown`, the line of `new -P`, if one was asked for, once `pane`, the
    /// session's first, has started. No line is owed when start warnings
    /// were held for the client: attaching shows those, and where they show
    /// as a line rather than in a box, this one would replace them.
    fn attach_created(
        &mut self,
        client: ClientId,
        session: SessionId,
        terminal: HostTerminal,
        pane: PaneId,
        shown: Option<StartReply>,
    ) -> Result<Option<ServerMessage>, CommandError> {
        let warned = self.holds_start_warnings();
        let attached = self.attach_request(client, Some(session.to_string()), terminal)?;
        match shown {
            Some(_) if warned => {
                tracing::debug!(%client, "line of new -P not shown: start warnings are");
            }
            Some(line) => self.owe_start_reply(pane, client, line),
            None => {}
        }
        Ok(attached)
    }

    /// Answers `client` for `session`, which it found under `name` without
    /// attaching to it: at once, or, if `starting`, the session's first pane,
    /// has yet to start, by owing it the reply once that start settles.
    ///
    /// # Errors
    ///
    /// Those of [`State::describe_found`], when it is answered at once.
    fn answer_found(
        &mut self,
        client: ClientId,
        session: SessionId,
        name: String,
        starting: Option<PaneId>,
        print: Option<Format>,
    ) -> Result<Option<ServerMessage>, CommandError> {
        let Some(pane) = starting else {
            return self.describe_found(session, name, print.as_ref()).map(Some);
        };
        let reply = StartReply::SessionFound {
            session,
            name,
            print,
        };
        self.owe_start_reply(pane, client, reply);
        Ok(None)
    }
}
