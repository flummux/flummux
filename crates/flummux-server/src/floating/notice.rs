//! What a message says and how it is shown, in a box or on a client's
//! message line.

use std::time::{Duration, Instant};

use flummux_config::{BoxPosition, MessageType};

use super::{KeyRule, Screen};
use crate::format::Span;
use crate::render::{MESSAGE_STYLE, NoticeLabels, Panel, lay_out_notice, text_width};

/// What comes before who sent a message, if an agent did.
const SENDER: &str = "From ";
/// The title of a message's box, unless an agent sent the message.
pub(crate) const NOTICE_TITLE: &str = "Message";
/// The text on the bottom edge of a box that a key closes.
const CLOSING_FOOTER: &str = "any key closes";

/// A message to show one client: what it says and how it is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Notice {
    /// Its text as a box shows it, over the terminal's default style.
    pub(crate) boxed: Vec<Span>,
    /// Its text as a line shows it, over
    /// [`MESSAGE_STYLE`](crate::render::MESSAGE_STYLE).
    pub(crate) line: Vec<Span>,
    /// What it is shown as, when there is room for a box.
    pub(crate) kind: MessageType,
    /// Where its box goes.
    pub(crate) position: BoxPosition,
    /// How long it stays once shown; `None`: until a key.
    pub(crate) lasts: Option<Duration>,
    /// The title of its box.
    pub(crate) title: String,
    /// How many columns of `title` its box must show: with room for fewer it
    /// does not fit.
    pub(crate) title_needs: usize,
}

impl Notice {
    /// This message, marked as sent by the agent `who`, which begins with
    /// its `id`: in the title of a box, and before the text of a line, where
    /// nothing the agent wrote comes before it. A box too narrow for the id
    /// does not fit, and a line is cut at its end, so neither shows the text
    /// alone.
    pub(crate) fn sent_by(mut self, id: &str, who: &str) -> Notice {
        self.title = format!("{SENDER}{who}");
        self.title_needs = text_width(SENDER) + text_width(id);
        let from = Span {
            style: MESSAGE_STYLE,
            text: format!("{}: ", self.title),
        };
        self.line.insert(0, from);
        self
    }

    /// The text on the bottom edge of its box, which takes `keys`: how to
    /// close it, if a key does.
    pub(super) fn footer(&self, keys: &KeyRule) -> Option<&'static str> {
        (*keys == KeyRule::AnyCloses || self.lasts.is_none()).then_some(CLOSING_FOOTER)
    }

    /// Its box, which takes `keys`, laid out on `screen`; `None` when it does
    /// not fit there.
    pub(super) fn panel(&self, keys: &KeyRule, screen: Screen) -> Option<Panel> {
        let labels = NoticeLabels {
            title: &self.title,
            title_needs: self.title_needs,
            footer: self.footer(keys),
        };
        lay_out_notice(&self.boxed, labels, screen, self.position)
    }

    /// When it goes by itself if it is shown at `now`.
    pub(super) fn expiry(&self, now: Instant) -> Option<Instant> {
        self.lasts.map(|time| now + time)
    }
}
