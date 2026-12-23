//! Showing a client a message, in a box over its panes or on a line across
//! the status bar's row, or its bottom row without a bar, and taking it down
//! again.

use flummux_config::MessageType;

use crate::command::{
    Actor, Command, CommandError, DisplayText, InSession, MessageOverrides, Outcome, PaneFields,
    Shown,
};
use crate::format::{Context, Span};
#[cfg(test)]
use crate::layout::Rect;
use crate::model::{ClientEntry, ClientId, Message};
#[cfg(test)]
use crate::notices::Notices;
use crate::notices::{NOTICE_TITLE, Notice, Unshown};
use crate::render::{BorderStyle, MESSAGE_STYLE};
use crate::settings::MessageSettings;
use crate::state::State;
use crate::state::floating::screen_of;

impl State {
    /// Runs a command that shows `client` something over its panes, which
    /// [`Self::execute`] sends here. Any other command shows nothing and
    /// fails as [`CommandError::ClientNotFound`].
    pub(super) fn execute_display(
        &mut self,
        actor: &Actor,
        client: ClientId,
        cmd: Command,
    ) -> Result<Outcome, CommandError> {
        match cmd {
            Command::DisplayMessage {
                text, overrides, ..
            } => self.show_message(actor, client, &text, &overrides),
            Command::DisplayPanes { .. } => self.display_panes(client),
            Command::ChooseTree { options, .. } => self.choose_tree(actor, client, options),
            _ => Err(CommandError::ClientNotFound(client)),
        }
    }

    /// Shows the message `text` to `client` as `[options.message]` says where
    /// `overrides` does not: a plain text as it is written, a format expanded
    /// against its pane, with its styles. One that an agent sent says so.
    ///
    /// # Errors
    ///
    /// [`CommandError::PaneNotFound`] if a format's pane has gone,
    /// [`CommandError::Format`] if its expansion passes a bound, and
    /// [`CommandError::ClientNotFound`] if `client` has gone.
    fn show_message(
        &mut self,
        actor: &Actor,
        client: ClientId,
        text: &DisplayText,
        overrides: &MessageOverrides,
    ) -> Result<Outcome, CommandError> {
        let settings = self.config.message.with(overrides);
        let notice = match text.shown() {
            Shown::Plain(text) => plain_notice(text.clone(), settings),
            Shown::Format { format, pane } => {
                let row = self.pane_row(*pane, PaneFields::written_by(Some(format)))?;
                let ctx = Context {
                    row: &row,
                    user: self.user_values(row.session_id()),
                };
                let boxed = format.expand_styled(&ctx, BorderStyle::PLAIN)?;
                let line = format.expand_styled(&ctx, MESSAGE_STYLE)?;
                notice(boxed, line, settings)
            }
        };
        let notice = match actor {
            Actor::Agent { id, .. } => notice.sent_by(&id.to_string(), &self.agent_text(*id)),
            Actor::Human { .. } => notice,
        };
        self.show_notice(client, notice)
    }

    /// Shows `text` to `client` as `[options.message]` says, as
    /// [`State::show_notice`] does.
    ///
    /// # Errors
    ///
    /// [`CommandError::ClientNotFound`] if `client` is not connected.
    pub(crate) fn display_message(
        &mut self,
        client: ClientId,
        text: String,
    ) -> Result<Outcome, CommandError> {
        self.show_notice(client, self.text_notice(text))
    }

    /// `text` as a message without styles of its own, shown as
    /// `[options.message]` says.
    pub(in crate::state) fn text_notice(&self, text: String) -> Notice {
        plain_notice(text, self.config.message)
    }

    /// Shows `notice` to `client`: in a box, or on its message line when the
    /// message is a [`MessageType::Line`], there is no room for its box, or
    /// the client is attached to nothing. Neither a box nor a line takes the
    /// other down; a line replaces the line before it, and which boxes a box
    /// replaces is for [`Notices::push`](crate::notices::Notices::push) to
    /// say.
    ///
    /// # Errors
    ///
    /// [`CommandError::ClientNotFound`] if `client` is not connected.
    pub(in crate::state) fn show_notice(
        &mut self,
        client: ClientId,
        notice: Notice,
    ) -> Result<Outcome, CommandError> {
        let now = self.clock.now();
        let bar = self.config.status.position;
        self.show_on_client(client, |entry| {
            let unshown = if notice.kind == MessageType::Line || entry.attached.is_none() {
                vec![entry.notices.on_the_line(notice, now)]
            } else {
                let screen = screen_of(entry.size, bar);
                entry.notices.push(notice, screen, now)
            };
            for message in unshown {
                put_on_the_line(entry, message);
            }
        })
    }

    /// Lays `client`'s message boxes out again for its new size or status
    /// bar, each at the position it was opened with. One that no longer fits
    /// goes on the message line for the rest of its time, as
    /// [`move_to_the_line`] says.
    pub(in crate::state) fn resize_notices(&mut self, client: ClientId) {
        let bar = self.config.status.position;
        self.change_messages(client, |entry| {
            let unshown = entry.notices.resize(screen_of(entry.size, bar));
            for message in unshown {
                move_to_the_line(entry, message);
            }
            true
        });
    }

    /// Changes what `client` shows over its panes with `show`, and has its
    /// session redrawn.
    ///
    /// # Errors
    ///
    /// [`CommandError::ClientNotFound`] if `client` is not connected.
    pub(in crate::state) fn show_on_client(
        &mut self,
        client: ClientId,
        show: impl FnOnce(&mut ClientEntry),
    ) -> Result<Outcome, CommandError> {
        let entry = self
            .clients
            .get_mut(&client)
            .ok_or(CommandError::ClientNotFound(client))?;
        show(entry);
        self.redraw_client(client);
        Ok(Outcome::MessageShown)
    }

    /// Takes down what any key `client` types does, unless a message box
    /// takes it: its message line, which a warning that waits for it then
    /// has, and its boxes with no time limit that take no input.
    pub(in crate::state) fn clear_message(&mut self, client: ClientId) {
        self.change_messages(client, |entry| {
            let line = entry.message.take().is_some();
            fill_the_line(entry);
            entry.notices.close_untimed() || line
        });
    }

    /// Takes down the newest of `client`'s message boxes that takes input,
    /// and says whether there was one.
    pub(in crate::state) fn close_notice(&mut self, client: ClientId) -> bool {
        self.change_messages(client, |entry| entry.notices.close_newest_taking_input())
    }

    /// Takes down every message whose time is up. A warning that waits for
    /// the message line has it once it is free.
    pub(crate) fn expire_messages(&mut self) {
        let now = self.clock.now();
        for client in self.clients_due(now, ClientEntry::message_due) {
            self.change_messages(client, |entry| {
                let is_due = |line: &mut Message| line.expiry.is_some_and(|at| at <= now);
                let line = entry.message.take_if(is_due).is_some();
                fill_the_line(entry);
                entry.notices.expire(now) || line
            });
        }
    }

    /// What each of `client`'s message boxes says, oldest first; none for an
    /// unknown client.
    #[cfg(test)]
    pub(crate) fn notices_on(&self, client: ClientId) -> Vec<String> {
        self.of_notices(client, Notices::texts)
    }

    /// What `client`'s message line says, if it has one.
    #[cfg(test)]
    pub(crate) fn line_on(&self, client: ClientId) -> Option<String> {
        let entry = self.clients.get(&client)?;
        entry.message.as_ref().map(Message::text)
    }

    /// Where each of `client`'s message boxes is, oldest first; none for an
    /// unknown client.
    #[cfg(test)]
    pub(crate) fn notice_places(&self, client: ClientId) -> Vec<Rect> {
        self.of_notices(client, |notices| {
            notices.panels().map(|panel| panel.rect).collect()
        })
    }

    /// What `read` gives of `client`'s message boxes; none for an unknown
    /// client.
    #[cfg(test)]
    fn of_notices<T>(&self, client: ClientId, read: impl FnOnce(&Notices) -> Vec<T>) -> Vec<T> {
        let entry = self.clients.get(&client);
        entry.map_or_else(Vec::new, |entry| read(&entry.notices))
    }

    /// Runs `change` on `client`'s messages and has its session redrawn if
    /// it says it changed one, which is also what this returns.
    fn change_messages(
        &mut self,
        client: ClientId,
        change: impl FnOnce(&mut ClientEntry) -> bool,
    ) -> bool {
        let changed = self.clients.get_mut(&client).is_some_and(change);
        if changed {
            self.redraw_client(client);
        }
        changed
    }
}

/// `text` as a message without styles of its own, shown as `settings` say.
fn plain_notice(text: String, settings: MessageSettings) -> Notice {
    notice(
        plain(text.clone(), BorderStyle::PLAIN),
        plain(text, MESSAGE_STYLE),
        settings,
    )
}

/// The message that says `boxed` in a box and `line` on a line, shown as
/// `settings` say and transparent to input.
fn notice(boxed: Vec<Span>, line: Vec<Span>, settings: MessageSettings) -> Notice {
    Notice {
        boxed,
        line,
        kind: settings.kind,
        position: settings.position,
        lasts: settings.lasts,
        takes_input: false,
        title: NOTICE_TITLE.to_owned(),
        title_needs: 0,
    }
}

/// Puts `message` on `entry`'s message line, over whatever is there.
fn put_on_the_line(entry: &mut ClientEntry, message: Unshown) {
    entry.message = Some(Message::new(message, entry.size.cols));
}

/// Puts `message`, which lost its box, on `entry`'s message line if the line
/// is free or [yields to it](Message::yields_to). Otherwise a warning waits
/// for the line, and any other message is dropped.
fn move_to_the_line(entry: &mut ClientEntry, message: Unshown) {
    let is_free = |line: &Message| line.yields_to(&message);
    if entry.message.as_ref().is_none_or(is_free) {
        put_on_the_line(entry, message);
    } else if message.notice.takes_input {
        entry.notices.wait_for_the_line(message);
    }
}

/// Puts the next warning that waits for `entry`'s message line on it, if
/// the line is free and one does.
fn fill_the_line(entry: &mut ClientEntry) {
    if entry.message.is_none()
        && let Some(warning) = entry.notices.next_waiting()
    {
        put_on_the_line(entry, warning);
    }
}

/// `text` as one run in `style`.
fn plain(text: String, style: BorderStyle) -> Vec<Span> {
    vec![Span { style, text }]
}

#[cfg(test)]
mod tests;
