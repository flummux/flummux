//! The view of what the agents of a pane did, which `a` opens in place of
//! `choose-tree -A`'s list: opening it, its keys, and drawing it. It is no
//! command, since it changes only what one person's own box shows, and only a
//! key typed at that client opens it.

use flummux_protocol::Style;

use super::BoxTake;
use crate::command::dropped_line;
use crate::floating::BoxMouse;
use crate::floating::tree::Press;
use crate::floating::tree::activity::{ActivityLine, ActivityView, lines};
use crate::format::Span;
use crate::keys::Key;
use crate::local_time::Zone;
use crate::model::{ClientId, PaneId};
use crate::render::{Panel, line_cells};
use crate::state::{AgentHistory, Effect, State};

/// The footer on the view's frame while it shows everything.
const FOOTER: &str = "d denied only, q back";
/// The footer while it shows only what was denied or refused.
const REFUSED_FOOTER: &str = "d everything, q back";
/// What the view says when it has no entry to show.
const NOTHING_KEPT: &str = "no agent activity is kept for this pane";
/// What it says when nothing was denied or refused, and it shows only that.
const NOTHING_REFUSED: &str = "nothing was denied or refused";

/// Makes every line of a view.
type MakeLines<'a> = &'a dyn Fn(&ActivityView) -> Vec<ActivityLine>;

impl State {
    /// Shows what the agents of `pane` did in place of the list on `client`'s
    /// screen, and has the time zone read, before which it shows nothing.
    pub(super) fn open_activity(&mut self, client: ClientId, pane: PaneId) {
        let entry = self.clients.get_mut(&client);
        let Some(tree) = entry.and_then(|entry| entry.boxes.shown_tree_mut()) else {
            return;
        };
        tree.activity = Some(ActivityView::new(pane));
        self.effects.push(Effect::ReadZone(client));
        self.redraw_client(client);
    }

    /// Acts on `key`, typed into the view on `client`'s screen, which takes
    /// every key; `None` if it shows none.
    pub(super) fn press_activity(&mut self, client: ClientId, key: Key) -> Option<BoxTake> {
        self.act_on_activity(client, |view, rows, lines| view.press(key, rows, lines))
    }

    /// Acts on `input`, the mouse in the view on `client`'s screen; `None` if
    /// it shows none.
    pub(super) fn point_in_activity(
        &mut self,
        client: ClientId,
        input: BoxMouse,
    ) -> Option<BoxTake> {
        self.act_on_activity(client, |view, rows, lines| view.point(input, rows, lines))
    }

    /// Runs `act` on the view on `client`'s screen, given the rows of its body
    /// and what makes its lines, and goes back to the list or has the client
    /// redrawn, as `act` says. `None` if it shows no view.
    fn act_on_activity(
        &mut self,
        client: ClientId,
        act: impl FnOnce(&mut ActivityView, usize, MakeLines<'_>) -> Press,
    ) -> Option<BoxTake> {
        let boxes = &mut self.clients.get_mut(&client)?.boxes;
        let body = boxes.shown_tree()?.panel.body_size();
        let history = &self.agent_history;
        let lines = |view: &ActivityView| activity_lines(history, view, body.cols);
        let tree = boxes.shown_tree_mut()?;
        let view = tree.activity.as_mut()?;
        let done = act(view, usize::from(body.rows), &lines);
        if done == Press::Quit {
            tree.activity = None;
        }
        if done != Press::Ignored {
            self.redraw_client(client);
        }
        Some(BoxTake::Taken)
    }

    /// Has the view on `client`'s screen, if it still shows one, write its
    /// times in `zone`.
    pub(crate) fn zone_read(&mut self, client: ClientId, zone: Zone) {
        let entry = self.clients.get_mut(&client);
        let tree = entry.and_then(|entry| entry.boxes.shown_tree_mut());
        if let Some(view) = tree.and_then(|tree| tree.activity.as_mut()) {
            view.zone = Some(zone);
            self.redraw_client(client);
        }
    }

    /// Whether what agents did has changed since the view on `client`'s screen
    /// was drawn; `None` if it shows none.
    pub(in crate::state) fn activity_is_stale(&self, client: ClientId) -> Option<bool> {
        let view = self.tree_on(client)?.activity.as_ref()?;
        Some(view.drawn != self.agent_history.changes())
    }

    /// The view on `client`'s screen laid out for this frame, if it shows one,
    /// with an empty body until the time zone has been read.
    pub(in crate::state) fn refresh_activity(&mut self, client: ClientId) -> Option<Panel> {
        let boxes = &mut self.clients.get_mut(&client)?.boxes;
        let panel = boxes.shown_tree()?.panel.clone();
        let view = boxes.shown_tree_mut()?.activity.as_mut()?;
        let history = &self.agent_history;
        view.drawn = history.changes();
        let size = panel.body_size();
        let rows = usize::from(size.rows);
        let (mut lines, mut top) = (Vec::new(), 0);
        if view.zone.is_some() {
            lines = activity_lines(history, view, size.cols);
            top = view.settle(&lines, rows);
        }
        let in_sight = lines.into_iter().skip(top).take(rows);
        let body = in_sight.map(|ActivityLine { text, .. }| {
            let style = Style::DEFAULT;
            line_cells("", vec![Span { style, text }], size.cols, false)
        });
        let (only, footer) = if view.refused {
            (", denied only", REFUSED_FOOTER)
        } else {
            ("", FOOTER)
        };
        let title = format!("agent activity in {}{only}", view.pane);
        Some(panel.with_labels(&title, footer).with_body(body.collect()))
    }
}

/// Every line of `view`, `cols` columns wide: the entries of its pane in
/// `history`, or that there are none, then how many entries were dropped, if
/// any were. Until the time zone has been read the times are in UTC, which
/// takes as many columns as any other.
fn activity_lines(history: &AgentHistory, view: &ActivityView, cols: u16) -> Vec<ActivityLine> {
    let zone = view.zone.clone().unwrap_or_default();
    let rows = history.pane_activity(view.pane, view.refused).into_iter();
    let mut entries: Vec<(u64, String)> = rows
        .map(|(serial, row)| {
            let time = zone.date_and_time(row.time);
            (serial, format!("{time} {}", row.text))
        })
        .collect();
    if entries.is_empty() {
        let nothing = if view.refused {
            NOTHING_REFUSED
        } else {
            NOTHING_KEPT
        };
        entries.push((0, nothing.to_owned()));
    }
    entries.extend(dropped_line(history.dropped()).map(|line| (0, line)));
    lines(entries, cols)
}
