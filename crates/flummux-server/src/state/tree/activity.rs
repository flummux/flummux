//! The view of what the agents of a pane did, which `a` opens in place of
//! `choose-tree -A`'s list: opening it, its keys, and drawing it. It is no
//! command, since it changes only what one person's own box shows, and only a
//! key typed at that client opens it.

use flummux_protocol::Style;

use super::BoxTake;
use crate::command::dropped_line;
use crate::floating::tree::activity::{ActivityView, quits, wrapped};
use crate::format::Span;
use crate::keys::Key;
use crate::local_time::Zone;
use crate::model::{ClientId, PaneId};
use crate::render::{Panel, line_cells};
use crate::state::{Effect, State};

/// The footer on the view's frame.
const FOOTER: &str = "d denied only, q back";
/// What the view says when it has no entry to show.
const NOTHING_KEPT: &str = "no agent activity is kept for this pane";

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

    /// The view on `client`'s screen, if it shows one.
    pub(super) fn activity_on(&self, client: ClientId) -> Option<&ActivityView> {
        self.tree_on(client)?.activity.as_ref()
    }

    /// Acts on `key`, typed into the view on `client`'s screen, which takes
    /// every key; `None` if it shows none.
    pub(super) fn press_activity(&mut self, client: ClientId, key: Key) -> Option<BoxTake> {
        let tree = self.clients.get_mut(&client)?.boxes.shown_tree_mut()?;
        tree.activity.as_ref()?;
        if quits(key) {
            tree.activity = None;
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
        let view = self.activity_on(client)?;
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
        let cols = panel.body_size().cols;
        let mut lines = Vec::new();
        if let Some(zone) = &view.zone {
            for row in history.pane_activity(view.pane, false) {
                let entry = format!("{} {}", zone.date_and_time(row.time), row.text);
                lines.extend(wrapped(&entry, cols));
            }
            if lines.is_empty() {
                lines.extend(wrapped(NOTHING_KEPT, cols));
            }
            if let Some(dropped) = dropped_line(history.dropped()) {
                lines.extend(wrapped(&dropped, cols));
            }
        }
        let body = lines.into_iter().map(|text| {
            let style = Style::DEFAULT;
            line_cells("", vec![Span { style, text }], cols, false)
        });
        let title = format!("agent activity in {}", view.pane);
        Some(panel.with_labels(&title, FOOTER).with_body(body.collect()))
    }
}
