//! Arranging the panes of a window: preset layouts, swapping and rotating.

use super::State;
use super::panes::{layout_error, set_active};
use crate::command::{CommandError, LayoutChoice, Outcome};
use crate::layout::{LayoutError, MainPane, cycle};
use crate::model::{PaneId, Window, WindowId};

impl State {
    /// Arranges the panes of `window` as `choice` says.
    pub(super) fn select_layout(
        &mut self,
        window: WindowId,
        choice: LayoutChoice,
    ) -> Result<Outcome, CommandError> {
        self.rearrange(window, |found, main| {
            found.layout.select(choice, main);
            Ok(())
        })
    }

    /// Exchanges the places of `pane` and `with`, and makes `pane` the active
    /// pane if `focus`.
    pub(super) fn swap_panes(
        &mut self,
        pane: PaneId,
        with: PaneId,
        focus: bool,
    ) -> Result<Outcome, CommandError> {
        let window = self.locate(pane).ok_or(CommandError::PaneNotFound(pane))?;
        let other = self.locate(with).ok_or(CommandError::PaneNotFound(with))?;
        if window.window != other.window {
            return Err(CommandError::SeparateWindows(with, pane));
        }
        if pane == with {
            return Ok(Outcome::PanesArranged);
        }
        self.rearrange(window.window, |found, _| {
            found.layout.swap(with, pane)?;
            if focus {
                set_active(found, pane);
            }
            Ok(())
        })
    }

    /// Moves every pane of `window` one place along the layout order, and
    /// makes the pane that arrives in the active pane's place the active one.
    pub(super) fn rotate_window(
        &mut self,
        window: WindowId,
        down: bool,
    ) -> Result<Outcome, CommandError> {
        self.rearrange(window, |found, _| {
            let order = found.layout.panes();
            found.layout.rotate(down);
            if let Some(arrived) = cycle(&order, found.active, !down) {
                set_active(found, arrived);
            }
            Ok(())
        })
    }

    /// Runs `change` on `window` and unzooms it. A window of one pane is
    /// left as it is.
    fn rearrange(
        &mut self,
        window: WindowId,
        change: impl FnOnce(&mut Window, MainPane) -> Result<(), LayoutError>,
    ) -> Result<Outcome, CommandError> {
        let main = self.config.main_pane;
        let (session, found) = self.window_by_id_mut(window)?;
        if found.panes.len() < 2 {
            return Ok(Outcome::PanesArranged);
        }
        change(found, main).map_err(layout_error)?;
        found.zoomed = false;
        self.relayout(session);
        Ok(Outcome::PanesArranged)
    }
}

#[cfg(test)]
mod tests {
    use crate::outbox::OutboxReceiver;
    use flummux_config::Options;
    use flummux_protocol::Size;

    use flummux_config::InputMode;

    use super::super::harness::{
        Command, Harness, INPUT_BACKLOG, P0, P1, P2, Policy, WindowId, agent, denied_kind, human,
        new_window,
    };
    use crate::command::{Axis, CommandError, CommandKind, LayoutChoice, Outcome, Preset};
    use crate::layout::Rect;
    use crate::model::PaneId;
    use crate::settings::ServerConfig;

    const W0: WindowId = WindowId(0);
    const WANTS_FOCUS: &[u8] = b"\x1b[?1004h";
    const IN: &[u8] = b"\x1b[I";
    const OUT: &[u8] = b"\x1b[O";

    /// `%0`, `%1` and `%2` side by side in window `@0`, client 1 (80x24)
    /// looking at it, `%0` active.
    fn three() -> (Harness, OutboxReceiver) {
        Harness::viewing_split(&[(0, Axis::LeftRight, false), (1, Axis::LeftRight, false)])
    }

    /// Client 1 (80x24) looking at session `a` of a server whose `[options]`
    /// `edit` has changed.
    fn viewing_with(edit: impl FnOnce(&mut Options)) -> (Harness, OutboxReceiver) {
        let mut config = flummux_config::Config::default();
        edit(&mut config.options);
        let resolved = ServerConfig::resolve(&config, Some("/bin/sh")).unwrap();
        Harness::viewing_configured(resolved, INPUT_BACKLOG, Size::new(80, 24))
    }

    fn rect(col: u16, row: u16, cols: u16, rows: u16) -> Rect {
        Rect {
            col,
            row,
            cols,
            rows,
        }
    }

    fn layout(choice: LayoutChoice) -> Command {
        Command::SelectLayout { window: W0, choice }
    }

    fn swap(pane: PaneId, with: PaneId, focus: bool) -> Command {
        Command::SwapPane { pane, with, focus }
    }

    fn rotate(down: bool) -> Command {
        Command::RotateWindow { window: W0, down }
    }

    fn zoom(h: &mut Harness) {
        h.run(human(1), Command::ZoomPane { window: W0 }).unwrap();
        assert!(h.window_of(0).zoomed);
    }

    fn order(h: &Harness) -> Vec<PaneId> {
        h.window_of(0).layout.panes()
    }

    #[test]
    fn select_layout_arranges_and_unzooms() {
        let (mut h, _rx) = three();
        zoom(&mut h);
        let result = h.run(human(1), layout(LayoutChoice::Preset(Preset::EvenVertical)));
        assert_eq!(result.ok(), Some(Outcome::PanesArranged));
        assert!(!h.window_of(0).zoomed);
        assert_eq!(
            h.window_of(0).layout.rects(),
            [
                (P0, rect(0, 0, 80, 8)),
                (P1, rect(0, 9, 80, 7)),
                (P2, rect(0, 17, 80, 7))
            ]
        );
        assert_eq!(
            h.window_of(0).layout.last_preset(),
            Some(Preset::EvenVertical)
        );
    }

    #[test]
    fn main_layouts_read_the_option() {
        let (mut h, _rx) = viewing_with(|o| o.main_pane_width = 50);
        h.splits(&[(0, Axis::LeftRight, false), (1, Axis::LeftRight, false)]);
        h.run(human(1), layout(LayoutChoice::Preset(Preset::MainVertical)))
            .unwrap();
        assert_eq!(h.window_of(0).layout.rect_of(P0), Some(rect(0, 0, 50, 24)));
    }

    #[test]
    fn reapply_with_no_preset_only_unzooms() {
        let (mut h, _rx) = three();
        let before = h.window_of(0).layout.clone();
        zoom(&mut h);
        let result = h.run(human(1), layout(LayoutChoice::Reapply));
        assert_eq!(result.ok(), Some(Outcome::PanesArranged));
        assert!(!h.window_of(0).zoomed);
        assert_eq!(h.window_of(0).layout, before);
    }

    #[test]
    fn next_layout_cycles_all_seven_and_survives_a_closed_pane() {
        let (mut h, _rx) = three();
        for expected in Preset::ALL.into_iter().chain([Preset::EvenHorizontal]) {
            h.run(human(1), layout(LayoutChoice::Next)).unwrap();
            assert_eq!(h.window_of(0).layout.last_preset(), Some(expected));
        }
        h.run(human(1), Command::KillPane { pane: P2 }).unwrap();
        assert_eq!(order(&h).len(), 2);
        h.run(human(1), layout(LayoutChoice::Next)).unwrap();
        assert_eq!(
            h.window_of(0).layout.last_preset(),
            Some(Preset::EvenVertical)
        );
        h.run(human(1), layout(LayoutChoice::Previous)).unwrap();
        assert_eq!(
            h.window_of(0).layout.last_preset(),
            Some(Preset::EvenHorizontal)
        );
    }

    #[test]
    fn swap_without_d_makes_the_target_active() {
        let (mut h, _rx) = three();
        h.run(human(1), swap(P2, P1, true)).unwrap();
        assert_eq!(order(&h), [P0, P2, P1]);
        assert_eq!(h.focus_of(0), (P2, Some(P0)));

        let (mut h, _rx) = three();
        h.run(human(1), swap(P0, P1, true)).unwrap();
        assert_eq!(order(&h), [P1, P0, P2]);
        assert_eq!(h.focus_of(0), (P0, None));
    }

    #[test]
    fn swap_with_d_keeps_the_active_pane() {
        let (mut h, _rx) = three();
        let focus = h.focus_of(0);
        h.run(human(1), swap(P0, P1, false)).unwrap();
        assert_eq!(order(&h), [P1, P0, P2]);
        assert_eq!(h.focus_of(0), focus);
        assert_eq!(focus.0, P0);
    }

    #[test]
    fn swap_exchanges_rectangles_and_unzooms() {
        let (mut h, _rx) = three();
        let before = h.window_of(0).layout.rects();
        zoom(&mut h);
        h.run(human(1), swap(P0, P2, false)).unwrap();
        assert!(!h.window_of(0).zoomed);
        let after = h.window_of(0).layout.rects();
        assert_eq!(after[0], (P2, before[0].1));
        assert_eq!(after[1], before[1]);
        assert_eq!(after[2], (P0, before[2].1));
    }

    #[test]
    fn swap_with_itself_or_in_one_pane_changes_nothing() {
        let (mut h, _rx) = three();
        zoom(&mut h);
        let before = h.window_of(0).layout.clone();
        let result = h.run(human(1), swap(P1, P1, true));
        assert_eq!(result.ok(), Some(Outcome::PanesArranged));
        assert!(h.window_of(0).zoomed);
        assert_eq!(h.window_of(0).layout, before);
        assert_eq!(h.focus_of(0), (P0, None));

        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let before = h.window_of(0).layout.clone();
        for command in [
            swap(P0, P0, true),
            layout(LayoutChoice::Preset(Preset::Tiled)),
            layout(LayoutChoice::Next),
            rotate(true),
        ] {
            let result = h.run(human(1), command.clone());
            assert_eq!(result.ok(), Some(Outcome::PanesArranged), "{command:?}");
            assert_eq!(h.window_of(0).layout, before, "{command:?}");
            assert_eq!(h.focus_of(0), (P0, None), "{command:?}");
        }
    }

    #[test]
    fn swap_across_windows_is_refused_and_changes_nothing() {
        let (mut h, _rx) = three();
        let (_, far) = h.new_window(0, false);
        assert_eq!(far, PaneId(3));
        let before = (
            h.window_of(0).layout.clone(),
            h.focus_of(0),
            h.window_of(3).layout.clone(),
            h.focus_of(3),
        );
        let result = h.run(human(1), swap(far, P1, true));
        let Err(error @ CommandError::SeparateWindows(..)) = result else {
            panic!("expected SeparateWindows, got {result:?}");
        };
        assert!(matches!(error, CommandError::SeparateWindows(a, b) if (a, b) == (P1, far)));
        assert_eq!(error.to_string(), "%1 and %3 are not in the same window");
        let after = (
            h.window_of(0).layout.clone(),
            h.focus_of(0),
            h.window_of(3).layout.clone(),
            h.focus_of(3),
        );
        assert_eq!(after, before);
    }

    #[test]
    fn rotate_keeps_the_active_place() {
        let (mut h, _rx) = three();
        h.run(human(1), rotate(false)).unwrap();
        assert_eq!(order(&h), [P1, P2, P0]);
        assert_eq!(h.focus_of(0), (P1, Some(P0)));

        let (mut h, _rx) = three();
        h.run(human(1), rotate(true)).unwrap();
        assert_eq!(order(&h), [P2, P0, P1]);
        assert_eq!(h.focus_of(0), (P2, Some(P0)));
    }

    #[test]
    fn rotating_two_panes_or_a_hidden_window() {
        let (mut h, _rx) = Harness::viewing_split(&[(0, Axis::LeftRight, false)]);
        h.run(human(1), rotate(false)).unwrap();
        assert_eq!(order(&h), [P1, P0]);
        let (mut h, _rx) = Harness::viewing_split(&[(0, Axis::LeftRight, false)]);
        h.run(human(1), rotate(true)).unwrap();
        assert_eq!(order(&h), [P1, P0]);

        let (mut h, _rx) = Harness::viewing_split(&[(0, Axis::LeftRight, false)]);
        let (hidden, first) = h.new_window(0, false);
        let second = h.split(first.0, Axis::LeftRight, false);
        let command = Command::RotateWindow {
            window: hidden,
            down: false,
        };
        h.run(human(1), command).unwrap();
        assert_eq!(h.window_of(first.0).layout.panes(), [second, first]);
        let focus = h.state.focus(crate::model::ClientId(1)).unwrap();
        assert_eq!((focus.window, focus.pane), (W0, P0));
    }

    #[test]
    fn a_missing_window_or_pane_is_an_error() {
        let (mut h, _rx) = three();
        let gone = WindowId(9);
        let select = Command::SelectLayout {
            window: gone,
            choice: LayoutChoice::Next,
        };
        let turn = Command::RotateWindow {
            window: gone,
            down: true,
        };
        for command in [select, turn] {
            let result = h.run(human(1), command);
            assert!(matches!(result, Err(CommandError::WindowNotFound(id)) if id == gone));
        }
        let missing = PaneId(9);
        for command in [swap(missing, P0, true), swap(P0, missing, true)] {
            let result = h.run(human(1), command);
            assert!(matches!(result, Err(CommandError::PaneNotFound(id)) if id == missing));
        }
    }

    #[test]
    fn a_rotation_tells_the_panes_about_their_focus() {
        let (mut h, _rx) = viewing_with(|o| o.focus_events = true);
        h.splits(&[(0, Axis::LeftRight, false)]);
        h.state.pane_output(P0, WANTS_FOCUS);
        h.state.pane_output(P1, WANTS_FOCUS);
        h.requests(0);
        h.requests(1);
        h.run(human(1), rotate(false)).unwrap();
        assert_eq!(h.typed(0), [OUT.to_vec()]);
        assert_eq!(h.typed(1), [IN.to_vec()]);
    }

    const UNZOOM_DENIED: &str = "pane.zoom denied: this would unzoom a pane the agent did not create, which needs pane.zoom in [agents] allow";

    fn allow(h: &mut Harness, kinds: impl IntoIterator<Item = CommandKind>) {
        h.state.config.policy = Policy::with_dangerous(kinds, InputMode::OwnPanes);
    }

    /// A window `@1` of agent 7's, with two of its panes, as `(window, pane)`
    /// of the window and its first pane.
    fn agents_window(h: &mut Harness) -> (WindowId, PaneId) {
        let Ok(Outcome::WindowCreated { window, pane }) = h.run(agent(7), new_window(0, false))
        else {
            panic!("agent 7 could not open a window");
        };
        h.agent_split(7, pane.0);
        (window, pane)
    }

    #[test]
    fn an_agent_arranges_only_windows_it_made() {
        let (mut h, _rx) = Harness::viewing_agent_split();
        let mixed = h.run(agent(7), layout(LayoutChoice::Next));
        assert_eq!(denied_kind(&mixed), Some(CommandKind::WindowLayout));
        assert_eq!(h.window_of(0).layout.last_preset(), None);

        let (window, _) = agents_window(&mut h);
        let own = Command::SelectLayout {
            window,
            choice: LayoutChoice::Next,
        };
        assert_eq!(h.run(agent(7), own).ok(), Some(Outcome::PanesArranged));

        allow(&mut h, [CommandKind::WindowLayout]);
        let allowed = h.run(agent(7), layout(LayoutChoice::Next));
        assert_eq!(allowed.ok(), Some(Outcome::PanesArranged));
        assert_eq!(
            h.window_of(0).layout.last_preset(),
            Some(Preset::EvenHorizontal)
        );
    }

    #[test]
    fn an_agent_swaps_only_its_own_panes() {
        let (mut h, _rx) = Harness::viewing_agent_split();
        assert_eq!(h.agent_split(7, 1), P2);
        let own = h.run(agent(7), swap(P2, P1, false));
        assert_eq!(own.ok(), Some(Outcome::PanesArranged));
        assert_eq!(order(&h), [P0, P2, P1]);

        let persons = h.run(agent(7), swap(P2, P0, false));
        assert_eq!(denied_kind(&persons), Some(CommandKind::SwapPane));
        assert_eq!(order(&h), [P0, P2, P1]);

        let focusing = h.run(agent(7), swap(P2, P1, true));
        assert_eq!(denied_kind(&focusing), Some(CommandKind::SelectPane));
        assert_eq!(h.focus_of(0), (P0, None));

        allow(&mut h, [CommandKind::SwapPane, CommandKind::SelectPane]);
        assert!(h.run(agent(7), swap(P2, P0, true)).is_ok());
        assert_eq!(order(&h), [P2, P0, P1]);
        assert_eq!(h.focus_of(0), (P2, Some(P0)));
    }

    #[test]
    fn an_agents_rotation_needs_focus() {
        let (mut h, _rx) = Harness::viewing_agent_split();
        let (window, pane) = agents_window(&mut h);
        let before = h.window_of(pane.0).layout.clone();
        let turn = Command::RotateWindow {
            window,
            down: false,
        };
        let denied = h.run(agent(7), turn.clone());
        assert_eq!(denied_kind(&denied), Some(CommandKind::SelectPane));
        assert_eq!(h.window_of(pane.0).layout, before);
        allow(&mut h, [CommandKind::SelectPane]);
        assert_eq!(h.run(agent(7), turn).ok(), Some(Outcome::PanesArranged));
        assert_ne!(h.window_of(pane.0).layout, before);
    }

    #[test]
    fn an_agents_rearrangement_of_a_zoomed_persons_pane_is_checked_as_a_zoom() {
        let (mut h, _rx) = Harness::viewing_agent_split();
        zoom(&mut h);
        allow(
            &mut h,
            [
                CommandKind::WindowLayout,
                CommandKind::SwapPane,
                CommandKind::SelectPane,
            ],
        );
        let before = h.window_of(0).layout.clone();
        for command in [
            layout(LayoutChoice::Preset(Preset::Tiled)),
            rotate(false),
            swap(P1, P0, false),
        ] {
            let result = h.run(agent(7), command.clone());
            assert_eq!(
                denied_kind(&result),
                Some(CommandKind::ZoomPane),
                "{command:?}"
            );
            assert_eq!(
                result.unwrap_err().to_string(),
                UNZOOM_DENIED,
                "{command:?}"
            );
            assert!(h.window_of(0).zoomed, "{command:?}");
            assert_eq!(h.window_of(0).layout, before, "{command:?}");
        }
        allow(
            &mut h,
            [
                CommandKind::WindowLayout,
                CommandKind::SwapPane,
                CommandKind::ZoomPane,
            ],
        );
        assert!(h.run(agent(7), layout(LayoutChoice::Reapply)).is_ok());
        assert!(!h.window_of(0).zoomed);
    }
}
