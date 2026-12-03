//! Creating sessions and attaching clients to them.

use std::path::PathBuf;

use flummux_protocol::{DetachReason, Size};

use super::State;
use crate::command::{Actor, CommandError, Outcome};
use crate::model::{ClientId, Session, SessionId, Window};

/// The longest session name, in bytes.
const MAX_NAME_BYTES: usize = 64;

impl State {
    pub(super) fn new_session(
        &mut self,
        actor: &Actor,
        name: Option<String>,
        command: Option<Vec<String>>,
        cwd: Option<PathBuf>,
        size: Size,
    ) -> Result<Outcome, CommandError> {
        let name = match name {
            Some(name) => self.validate_name(name)?,
            None => self.default_name(),
        };
        let size = Size::new(size.cols, size.rows);
        let pane = self.spawn_pane(actor, command, cwd.clone(), size)?;
        let id = SessionId(self.next_session);
        self.next_session += 1;
        let window = self.take_window_id();
        let session = Session {
            id,
            name: name.clone(),
            windows: [(
                window,
                Window::new(window, self.config.windows.base_index, pane),
            )]
            .into(),
            active: window,
            last_window: None,
            size,
            cwd,
            resize_pending: false,
            dirty: false,
        };
        self.sessions.insert(id, session);
        self.touch(id);
        Ok(Outcome::SessionCreated { session: id, name })
    }

    fn validate_name(&self, name: String) -> Result<String, CommandError> {
        if name.is_empty()
            || name.len() > MAX_NAME_BYTES
            || name.contains(':')
            || name.contains('.')
            // The exit line prints the name to the user's terminal, where a
            // control character would be interpreted as an escape sequence.
            || name.chars().any(char::is_control)
        {
            return Err(CommandError::InvalidSessionName(name));
        }
        if self.sessions.values().any(|s| s.name == name) {
            return Err(CommandError::DuplicateSession(name));
        }
        Ok(name)
    }

    /// The smallest non-negative integer no session is named after (one of
    /// `0..=len` is always free), so names freed by exited sessions are reused
    /// like tmux does.
    fn default_name(&self) -> String {
        (0..=self.sessions.len())
            .map(|n| n.to_string())
            .find(|n| self.sessions.values().all(|s| &s.name != n))
            .unwrap_or_default()
    }

    pub(super) fn attach_client(
        &mut self,
        client: ClientId,
        target: Option<String>,
    ) -> Result<Outcome, CommandError> {
        if !self.clients.contains_key(&client) {
            return Err(CommandError::ClientNotFound(client));
        }
        let session = self.find_session(target)?;
        let old = self.clients.get_mut(&client).and_then(|c| {
            c.needs_full = true;
            c.host_focused = true;
            c.attached.replace(session)
        });
        if let Some(old) = old.filter(|old| *old != session) {
            self.recompute_size(old);
        }
        self.recompute_size(session);
        self.touch(session);
        let name = self
            .sessions
            .get(&session)
            .map(|s| s.name.clone())
            .unwrap_or_default();
        Ok(Outcome::Attached { session, name })
    }

    fn find_session(&self, target: Option<String>) -> Result<SessionId, CommandError> {
        if self.sessions.is_empty() {
            return Err(CommandError::NoSessions);
        }
        match target {
            None => self.usage.last().copied().ok_or(CommandError::NoSessions),
            Some(name) => self
                .sessions
                .values()
                .find(|s| s.name == name)
                .map(|s| s.id)
                .ok_or(CommandError::SessionNotFound(name)),
        }
    }

    pub(super) fn detach_client(&mut self, client: ClientId) -> Result<Outcome, CommandError> {
        let entry = self
            .clients
            .get_mut(&client)
            .ok_or(CommandError::ClientNotFound(client))?;
        entry.message = None;
        if let Some(old) = entry.attached.take() {
            self.send_detached(client, DetachReason::Requested);
            self.recompute_size(old);
        }
        Ok(Outcome::Detached)
    }

    pub(super) fn resize_client(
        &mut self,
        client: ClientId,
        size: Size,
    ) -> Result<Outcome, CommandError> {
        let entry = self
            .clients
            .get_mut(&client)
            .ok_or(CommandError::ClientNotFound(client))?;
        entry.size = Size::new(size.cols, size.rows);
        if let Some(message) = &mut entry.message {
            message.relayout(size.cols);
        }
        entry.needs_full = true;
        if let Some(session) = entry.attached {
            self.recompute_size(session);
        }
        Ok(Outcome::Resized)
    }
}

#[cfg(test)]
mod tests;
