//! Messages in boxes over one client's panes: which are up, where each is
//! and what takes it down. A prompt is not one of them; it is a
//! [`Float`](crate::floating::Float), drawn over them and given keys first.

use std::time::{Duration, Instant};

use flummux_config::{BoxPosition, MessageType};

use crate::floating::Screen;
use crate::format::Span;
use crate::keys::{BoxKind, Taker};
use crate::render::{MESSAGE_STYLE, NoticeLabels, Panel, lay_out_notice, text_width};

/// What comes before who sent a message, if an agent did.
const SENDER: &str = "From ";
/// The most message boxes one client shows.
const MAX_NOTICES: usize = 1;
/// The most warnings that wait for one client's message line.
const MAX_WAITING: usize = 8;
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
    /// Whether its box takes the client's keys and pastes, which then reach
    /// nothing else. A box that does not is transparent to them.
    pub(crate) takes_input: bool,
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

    /// The text on its box's bottom edge: how to close it, if a key does.
    fn footer(&self) -> Option<&'static str> {
        (self.takes_input || self.lasts.is_none()).then_some(CLOSING_FOOTER)
    }

    /// Its box laid out on `screen`; `None` when it does not fit there.
    fn panel(&self, screen: Screen) -> Option<Panel> {
        let labels = NoticeLabels {
            title: &self.title,
            title_needs: self.title_needs,
            footer: self.footer(),
        };
        lay_out_notice(&self.boxed, labels, screen, self.position)
    }

    /// When it goes by itself if it is shown at `now`.
    fn expiry(&self, now: Instant) -> Option<Instant> {
        self.lasts.map(|time| now + time)
    }
}

/// A message that has no box, and so goes on the client's message line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unshown {
    /// The message.
    pub(crate) notice: Notice,
    /// The moment the line should go by itself, if it does.
    pub(crate) expiry: Option<Instant>,
    /// Which of the messages shown to the client it is, counting from 1: a
    /// newer one has a higher number.
    pub(crate) nth: u64,
}

/// A message in a box on a client's screen.
#[derive(Debug)]
struct Up {
    notice: Notice,
    /// Its box laid out for the client's screen.
    panel: Panel,
    /// The moment it goes away by itself, if it does.
    expiry: Option<Instant>,
    /// Which of the messages shown to the client it is, counting from 1.
    nth: u64,
}

/// The message boxes on one client's screen, at most [`MAX_NOTICES`], and
/// the warnings that lost theirs and wait for its message line.
#[derive(Debug, Default)]
pub(crate) struct Notices {
    /// The boxes, oldest first.
    up: Vec<Up>,
    /// The warnings that wait for the line, the next to have it last.
    waiting: Vec<Unshown>,
    /// How many messages the client has been shown, in boxes or not, so
    /// that each has a number of its own.
    shown: u64,
}

impl Notices {
    /// Shows `notice` in a box on `screen` from `now`, and gives back what
    /// must go on the line instead: `notice` itself when its box does not
    /// fit, or when it takes no input and boxes that do leave it no room.
    /// Past [`MAX_NOTICES`] the oldest box that takes no input makes room,
    /// or for a `notice` that takes input, failing that the oldest box.
    pub(crate) fn push(
        &mut self,
        notice: Notice,
        screen: impl Into<Screen>,
        now: Instant,
    ) -> Vec<Unshown> {
        let Some(panel) = notice.panel(screen.into()) else {
            return vec![self.on_the_line(notice, now)];
        };
        if self.up.len() >= MAX_NOTICES {
            let transparent = self.up.iter().position(|up| !up.notice.takes_input);
            let Some(oldest) = transparent.or(notice.takes_input.then_some(0)) else {
                return vec![self.on_the_line(notice, now)];
            };
            self.up.remove(oldest);
        }
        let nth = self.number();
        self.up.push(Up {
            expiry: notice.expiry(now),
            notice,
            panel,
            nth,
        });
        Vec::new()
    }

    /// `notice`, first shown at `now`, for the line rather than a box.
    pub(crate) fn on_the_line(&mut self, notice: Notice, now: Instant) -> Unshown {
        Unshown {
            expiry: notice.expiry(now),
            notice,
            nth: self.number(),
        }
    }

    /// The number of the message the client is shown next.
    fn number(&mut self) -> u64 {
        self.shown += 1;
        self.shown
    }

    /// Keeps `warning`, which lost its box while the line was taken, until
    /// [`Notices::next_waiting`] gives it. Past [`MAX_WAITING`] the one that
    /// would have the line last goes.
    pub(crate) fn wait_for_the_line(&mut self, warning: Unshown) {
        if self.waiting.len() >= MAX_WAITING {
            self.waiting.remove(0);
        }
        self.waiting.push(warning);
    }

    /// The warning that has the line next, once it is free: the last to have
    /// lost its box.
    pub(crate) fn next_waiting(&mut self) -> Option<Unshown> {
        self.waiting.pop()
    }

    /// Takes down every box whose time is up at `now`, and says whether
    /// there was one.
    pub(crate) fn expire(&mut self, now: Instant) -> bool {
        self.close_each(|up| up.expiry.is_some_and(|expiry| expiry <= now))
    }

    /// When the first box to go by itself does, if one does.
    pub(crate) fn due(&self) -> Option<Instant> {
        self.up.iter().filter_map(|up| up.expiry).min()
    }

    /// Lays every box out again on `screen`, each at its own position, and
    /// gives back those that no longer fit, which keep what is left of their
    /// time.
    pub(crate) fn resize(&mut self, screen: impl Into<Screen>) -> Vec<Unshown> {
        let screen = screen.into();
        let mut unshown = Vec::new();
        for up in std::mem::take(&mut self.up) {
            match up.notice.panel(screen) {
                Some(panel) => self.up.push(Up { panel, ..up }),
                None => unshown.push(Unshown {
                    notice: up.notice,
                    expiry: up.expiry,
                    nth: up.nth,
                }),
            }
        }
        unshown
    }

    /// Takes down the newest box that takes input, and says whether there
    /// was one.
    pub(crate) fn close_newest_taking_input(&mut self) -> bool {
        let newest = self.up.iter().rposition(|up| up.notice.takes_input);
        newest.map(|at| self.up.remove(at)).is_some()
    }

    /// Takes down every box that takes no input and has no time limit, and
    /// says whether there was one.
    pub(crate) fn close_untimed(&mut self) -> bool {
        self.close_each(|up| !up.notice.takes_input && up.expiry.is_none())
    }

    /// Takes down every box, and forgets the warnings that wait.
    pub(crate) fn close_all(&mut self) {
        self.up.clear();
        self.waiting.clear();
    }

    /// How the newest box that takes input takes the client's keys, if there
    /// is one.
    pub(crate) fn taker(&self) -> Option<Taker> {
        let newest = self.up.iter().rfind(|up| up.notice.takes_input)?;
        Some(Taker::Box {
            nth: newest.nth,
            kind: BoxKind::AnyCloses,
        })
    }

    /// The boxes to draw, oldest first.
    pub(crate) fn panels(&self) -> impl Iterator<Item = &Panel> {
        self.up.iter().map(|up| &up.panel)
    }

    /// Takes down every box `closes` picks, and says whether there was one.
    fn close_each(&mut self, closes: impl Fn(&Up) -> bool) -> bool {
        let before = self.up.len();
        self.up.retain(|up| !closes(up));
        self.up.len() < before
    }

    /// What each box says, oldest first.
    #[cfg(test)]
    pub(crate) fn texts(&self) -> Vec<String> {
        let text = |up: &Up| up.notice.boxed.iter().map(|s| s.text.as_str()).collect();
        self.up.iter().map(text).collect()
    }
}

#[cfg(test)]
mod tests {
    use flummux_protocol::Size;

    use super::*;
    use crate::render::BorderStyle;

    const SIZE: Size = Size { cols: 80, rows: 24 };
    /// Too small for any box.
    const TINY: Size = Size { cols: 5, rows: 5 };
    const SECOND: Duration = Duration::from_secs(1);
    /// Nothing for the line.
    const NOTHING: [Unshown; 0] = [];

    /// An ordinary message saying `text` for `lasts`.
    fn ordinary(text: &str, lasts: Option<Duration>) -> Notice {
        let spans = |style| {
            vec![Span {
                style,
                text: text.to_owned(),
            }]
        };
        Notice {
            boxed: spans(BorderStyle::PLAIN),
            line: spans(MESSAGE_STYLE),
            kind: MessageType::Box,
            position: BoxPosition::TopRight,
            lasts,
            takes_input: false,
            title: NOTICE_TITLE.to_owned(),
            title_needs: 0,
        }
    }

    /// A message saying `text` that takes input until a key closes it.
    fn warning(text: &str) -> Notice {
        Notice {
            takes_input: true,
            ..ordinary(text, None)
        }
    }

    /// Boxes holding `notice`, opened at `now`.
    fn holding(notice: Notice, now: Instant) -> Notices {
        let mut notices = Notices::default();
        assert_eq!(notices.push(notice, SIZE, now), NOTHING);
        notices
    }

    #[test]
    fn an_ordinary_message_replaces_an_ordinary_one() {
        let t0 = Instant::now();
        let mut notices = holding(ordinary("old", None), t0);
        let new = ordinary("new", Some(SECOND));
        assert_eq!(notices.push(new, SIZE, t0), NOTHING);
        assert_eq!(notices.texts(), ["new"]);
        assert_eq!(notices.due(), Some(t0 + SECOND));
    }

    #[test]
    fn a_warning_replaces_an_ordinary_message_and_a_warning() {
        let t0 = Instant::now();
        for old in [ordinary("old", None), warning("old")] {
            let mut notices = holding(old, t0);
            let before = notices.taker();
            assert_eq!(notices.push(warning("new"), SIZE, t0), NOTHING);
            assert_eq!(notices.texts(), ["new"]);
            assert!(notices.taker().is_some());
            assert_ne!(notices.taker(), before, "each box has its own number");
        }
    }

    #[test]
    fn an_ordinary_message_under_a_warning_is_handed_back_with_its_time_from_now() {
        let t0 = Instant::now();
        let mut notices = holding(warning("w"), t0);
        let refused = ordinary("x", Some(SECOND));
        let later = t0 + SECOND;
        let unshown = Unshown {
            notice: refused.clone(),
            expiry: Some(later + SECOND),
            nth: 2,
        };
        assert_eq!(notices.push(refused, SIZE, later), [unshown]);
        assert_eq!(notices.texts(), ["w"]);
    }

    #[test]
    fn a_message_that_fits_nowhere_is_handed_back_and_leaves_what_is_up() {
        let t0 = Instant::now();
        let mut notices = holding(ordinary("up", None), t0);
        let unshown = Unshown {
            notice: warning("w"),
            expiry: None,
            nth: 2,
        };
        assert_eq!(notices.push(warning("w"), TINY, t0), [unshown]);
        assert_eq!(notices.texts(), ["up"]);
    }

    #[test]
    fn a_box_with_no_room_for_an_agents_id_is_a_line_that_starts_with_it() {
        let sent = ordinary("x", None).sent_by("agent 0", "agent 0 claude");
        let now = Instant::now();
        // The title gets the terminal's columns less 8: 2 beside the box, 4
        // for its sides and 2 for the spaces around the title.
        for (cols, boxed) in [(20, true), (19, false)] {
            let mut notices = Notices::default();
            let unshown = notices.push(sent.clone(), Size::new(cols, 24), now);
            assert_eq!(notices.panels().count() == 1, boxed, "{cols} columns");
            for lost in unshown {
                assert_eq!(lost.notice.line[0].text, "From agent 0 claude: ");
            }
        }
    }

    #[test]
    fn a_message_goes_when_its_time_is_up_and_one_with_no_time_stays() {
        let t0 = Instant::now();
        let mut notices = holding(ordinary("x", Some(SECOND)), t0);
        assert!(!notices.expire(t0 + Duration::from_millis(999)));
        assert_eq!(notices.texts(), ["x"]);
        assert!(notices.expire(t0 + SECOND));
        assert_eq!(notices.panels().count(), 0);
        assert_eq!(notices.due(), None);
        assert!(!notices.expire(t0 + SECOND), "nothing left to end");

        let mut lasting = holding(ordinary("x", None), t0);
        assert_eq!(lasting.due(), None);
        assert!(!lasting.expire(t0 + 3600 * SECOND));
    }

    #[test]
    fn a_resize_moves_a_box_and_hands_back_one_that_no_longer_fits_with_its_own_time() {
        let t0 = Instant::now();
        let mut notices = holding(ordinary("x", Some(SECOND)), t0);
        assert_eq!(notices.resize(Size::new(60, 20)), NOTHING);
        let right: Vec<u16> = notices.panels().map(|p| p.rect.col + p.rect.cols).collect();
        assert_eq!(right, [60]);
        let unshown = Unshown {
            notice: ordinary("x", Some(SECOND)),
            expiry: Some(t0 + SECOND),
            nth: 1,
        };
        assert_eq!(notices.resize(TINY), [unshown]);
        assert_eq!(notices.panels().count(), 0);
    }

    #[test]
    fn the_last_warnings_to_wait_have_the_line_first_and_are_bounded() {
        let mut notices = Notices::default();
        let now = Instant::now();
        for n in 0..=MAX_WAITING {
            let lost = notices.on_the_line(warning(&n.to_string()), now);
            notices.wait_for_the_line(lost);
        }
        let given = std::iter::from_fn(|| notices.next_waiting());
        let texts: Vec<String> = given.map(|w| w.notice.line[0].text.clone()).collect();
        assert_eq!(texts, ["8", "7", "6", "5", "4", "3", "2", "1"]);
    }

    #[test]
    fn each_way_to_close_picks_its_own_kind_of_box() {
        let t0 = Instant::now();
        let mut taking = holding(warning("w"), t0);
        assert!(!taking.close_untimed(), "a warning is not transparent");
        assert!(taking.close_newest_taking_input());
        assert_eq!(taking.taker(), None);
        assert!(!taking.close_newest_taking_input());

        let mut untimed = holding(ordinary("x", None), t0);
        assert!(!untimed.close_newest_taking_input());
        assert!(untimed.close_untimed());
        assert!(!untimed.close_untimed());

        let mut timed = holding(ordinary("x", Some(SECOND)), t0);
        assert_eq!(timed.taker(), None);
        assert!(!timed.close_untimed());
        assert_eq!(timed.texts(), ["x"]);
        timed.close_all();
        assert_eq!(timed.panels().count(), 0);
    }

    #[test]
    fn only_a_box_a_key_closes_says_so() {
        let timed_warning = Notice {
            lasts: Some(SECOND),
            ..warning("x")
        };
        for (notice, says) in [
            (ordinary("x", Some(SECOND)), false),
            (ordinary("x", None), true),
            (warning("x"), true),
            (timed_warning, true),
        ] {
            assert_eq!(notice.footer().is_some(), says, "{notice:?}");
        }
    }
}
