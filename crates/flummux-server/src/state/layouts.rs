//! Arranging the panes of a window: preset layouts, swapping and rotating;
//! and resolving the panes that a break or a join names.

use super::State;
use super::panes::{layout_error, set_active};
use crate::bindings::{Arrange, PaneRef, SwapSource};
use crate::command::{Command, CommandError, LayoutChoice, Outcome};
use crate::layout::{LayoutError, MainPane, cycle};
use crate::model::{Focus, PaneId, Window, WindowId};

impl State {
    /// The command `arrange` stands for when it is run from `current`, with
    /// the windows and panes it names, and the pane to swap with, to break
    /// out or to join, resolved now, so that policy judges and a prompt names
    /// the panes that move.
    ///
    /// # Errors
    ///
    /// The [`CommandError`] of a target that names nothing.
    pub(crate) fn arrange_command(
        &self,
        arrange: &Arrange,
        current: Focus,
    ) -> Result<Command, CommandError> {
        let (sessions, session) = (&self.sessions, current.session);
        let pane_at = |target: &Option<PaneRef>| {
            target
                .as_ref()
                .map_or(Ok(current), |t| t.resolve(sessions, session))
        };
        match arrange {
            Arrange::Layout { target, choice } => Ok(Command::SelectLayout {
                window: pane_at(target)?.window,
                choice: *choice,
            }),
            Arrange::Rotate { target, down } => {
                let at = target
                    .as_ref()
                    .map_or(Ok(current), |t| t.resolve(sessions, session))?;
                Ok(Command::RotateWindow {
                    window: at.window,
                    down: *down,
                })
            }
            Arrange::Swap {
                target,
                source,
                focus,
            } => {
                let pane = pane_at(target)?.pane;
                let with = match source {
                    SwapSource::Current => current.pane,
                    SwapSource::Pane(source) => source.resolve(sessions, session)?.pane,
                    SwapSource::Next => self.pane_beside(pane, true)?,
                    SwapSource::Previous => self.pane_beside(pane, false)?,
                };
                Ok(Command::SwapPane {
                    pane,
                    with,
                    focus: *focus,
                })
            }
            Arrange::Break { source, focus } => Ok(Command::BreakPane {
                pane: pane_at(source)?.pane,
                to: source.as_ref().map(|_| session),
                focus: *focus,
            }),
            Arrange::Join {
                source,
                target,
                axis,
                focus,
            } => {
                let beside = pane_at(target)?.pane;
                Ok(Command::JoinPane {
                    pane: pane_at(source)?.pane,
                    beside,
                    axis: *axis,
                    focus: *focus,
                })
            }
        }
    }

    /// The pane after `pane` in its window's layout order, or before it if
    /// not `forward`, wrapping. A pane alone in its window is beside itself.
    ///
    /// # Errors
    ///
    /// [`CommandError::PaneNotFound`] when no window has `pane`.
    pub(crate) fn pane_beside(&self, pane: PaneId, forward: bool) -> Result<PaneId, CommandError> {
        let order = self
            .locate(pane)
            .and_then(|loc| self.window(loc))
            .map(|window| window.layout.panes())
            .ok_or(CommandError::PaneNotFound(pane))?;
        Ok(cycle(&order, pane, forward).unwrap_or(pane))
    }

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
    /// pane if `focus`. A swap of a pane with itself only unzooms its window.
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
            if !self.window(window).is_some_and(|found| found.zoomed) {
                return Ok(Outcome::PanesArranged);
            }
            return self.rearrange(window.window, |_, _| Ok(()));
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
        self.mark_dirty(session);
        Ok(Outcome::PanesArranged)
    }
}

#[cfg(test)]
mod tests {
    use crate::outbox::OutboxReceiver;

    use flummux_config::InputMode;

    use super::super::harness::{
        Command, Harness, INPUT_BACKLOG, P0, P1, P2, Policy, WindowId, agent, denied_kind, human,
    };
    use crate::bindings::{Arrange, PaneRef, SwapSource, WindowRef};
    use crate::command::{
        Actor, Axis, CommandError, CommandKind, LayoutChoice, Named, Outcome, Preset,
    };
    use crate::layout::{Layout, Rect};
    use crate::model::{ClientId, PaneId};

    const W0: WindowId = WindowId(0);
    const WANTS_FOCUS: &[u8] = b"\x1b[?1004h";
    const IN: &[u8] = b"\x1b[I";
    const OUT: &[u8] = b"\x1b[O";

    /// `%0`, `%1` and `%2` side by side in window `@0`, client 1 (80x24)
    /// looking at it, `%0` active.
    fn three() -> (Harness, OutboxReceiver) {
        Harness::viewing_split(&[(0, Axis::LeftRight, false), (1, Axis::LeftRight, false)])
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
        rotate_in(W0, down)
    }

    fn rotate_in(window: WindowId, down: bool) -> Command {
        Command::RotateWindow { window, down }
    }

    fn zoom(h: &mut Harness) {
        h.run(
            human(1),
            Command::ZoomPane {
                window: W0,
                pane: None,
            },
        )
        .unwrap();
        assert!(h.window_of(0).zoomed);
    }

    fn order(h: &Harness) -> Vec<PaneId> {
        h.window_of(0).layout.panes()
    }

    /// The preset `@0` was last arranged in.
    fn preset(h: &Harness) -> Option<Preset> {
        h.window_of(0).layout.last_preset()
    }

    /// Asserts that the panes of `@0` are in `places`, and that its active
    /// and last active panes are `focus`.
    fn assert_arranged(h: &Harness, places: [PaneId; 3], focus: (PaneId, Option<PaneId>)) {
        assert_eq!(order(h), places);
        assert_eq!(h.focus_of(0), focus);
    }

    /// [`three`] with `@0` zoomed, and the layout it had before.
    fn zoomed_three() -> (Harness, OutboxReceiver, Layout) {
        let (mut h, rx) = three();
        let before = h.window_of(0).layout.clone();
        zoom(&mut h);
        (h, rx, before)
    }

    /// Asserts that `command`, run by `actor`, unzooms `@0` and leaves its
    /// layout as `before` and `%0` active.
    fn assert_only_unzooms(h: &mut Harness, actor: Actor, command: &Command, before: &Layout) {
        let result = h.run(actor, command.clone());
        assert_eq!(result.ok(), Some(Outcome::PanesArranged), "{command:?}");
        assert!(!h.window_of(0).zoomed, "{command:?}");
        assert_eq!(&h.window_of(0).layout, before, "{command:?}");
        assert_eq!(h.focus_of(0), (P0, None), "{command:?}");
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
        assert_eq!(preset(&h), Some(Preset::EvenVertical));
    }

    #[test]
    fn main_layouts_read_the_option() {
        let (mut h, _rx) = Harness::viewing_with_options(|o| o.main_pane_width = 50);
        h.splits(&[(0, Axis::LeftRight, false), (1, Axis::LeftRight, false)]);
        h.run(human(1), layout(LayoutChoice::Preset(Preset::MainVertical)))
            .unwrap();
        assert_eq!(h.window_of(0).layout.rect_of(P0), Some(rect(0, 0, 50, 24)));
    }

    #[test]
    fn reapply_with_no_preset_only_unzooms() {
        let (mut h, _rx, before) = zoomed_three();
        assert_only_unzooms(&mut h, human(1), &layout(LayoutChoice::Reapply), &before);
    }

    #[test]
    fn next_layout_cycles_all_seven_and_survives_a_closed_pane() {
        let (mut h, _rx) = three();
        for expected in Preset::ALL.iter().copied().chain([Preset::EvenHorizontal]) {
            h.run(human(1), layout(LayoutChoice::Next)).unwrap();
            assert_eq!(preset(&h), Some(expected));
        }
        h.run(human(1), Command::KillPane { pane: P2 }).unwrap();
        assert_eq!(order(&h).len(), 2);
        h.run(human(1), layout(LayoutChoice::Next)).unwrap();
        assert_eq!(preset(&h), Some(Preset::EvenVertical));
        h.run(human(1), layout(LayoutChoice::Previous)).unwrap();
        assert_eq!(preset(&h), Some(Preset::EvenHorizontal));
    }

    #[test]
    fn swap_without_d_makes_the_target_active() {
        let (mut h, _rx) = three();
        h.run(human(1), swap(P2, P1, true)).unwrap();
        assert_arranged(&h, [P0, P2, P1], (P2, Some(P0)));

        let (mut h, _rx) = three();
        h.run(human(1), swap(P0, P1, true)).unwrap();
        assert_arranged(&h, [P1, P0, P2], (P0, None));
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
    fn swap_with_itself_only_unzooms_and_keeps_the_focus() {
        let (mut h, _rx, before) = zoomed_three();
        assert_only_unzooms(&mut h, human(1), &swap(P1, P1, true), &before);
        assert_only_unzooms(&mut h, human(1), &swap(P2, P2, true), &before);
    }

    #[test]
    fn swap_or_rearrange_in_one_pane_changes_nothing() {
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
        assert_arranged(&h, [P1, P2, P0], (P1, Some(P0)));

        let (mut h, _rx) = three();
        h.run(human(1), rotate(true)).unwrap();
        assert_arranged(&h, [P2, P0, P1], (P2, Some(P0)));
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
        h.run(human(1), rotate_in(hidden, false)).unwrap();
        assert_eq!(h.window_of(first.0).layout.panes(), [second, first]);
        let focus = h.state.focus(ClientId(1)).unwrap();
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
            h.assert_pane_not_found(human(1), command, missing);
        }
    }

    #[test]
    fn a_rotation_tells_the_panes_about_their_focus() {
        let (mut h, _rx) = Harness::viewing_with_options(|o| o.focus_events = true);
        h.splits(&[(0, Axis::LeftRight, false)]);
        h.state.pane_output(P0, WANTS_FOCUS);
        h.state.pane_output(P1, WANTS_FOCUS);
        h.requests(0);
        h.requests(1);
        h.run(human(1), rotate(false)).unwrap();
        assert_eq!(h.typed(0), [OUT.to_vec()]);
        assert_eq!(h.typed(1), [IN.to_vec()]);
    }

    fn arranged(h: &Harness, arrange: &Arrange) -> Result<Command, CommandError> {
        let current = h.state.focus(ClientId(1)).expect("client 1 is viewing");
        h.state.arrange_command(arrange, current)
    }

    #[test]
    fn a_join_resolves_its_panes_before_running() {
        let (h, _rx) = three();
        let pane = |id| Some(PaneRef::Id(PaneId(id)));
        let join = |source, target| {
            let arrange = Arrange::Join {
                source,
                target,
                axis: Axis::LeftRight,
                focus: true,
            };
            arranged(&h, &arrange).map_err(|err| err.to_string())
        };
        let joins = |pane, beside| {
            Ok(Command::JoinPane {
                pane,
                beside,
                axis: Axis::LeftRight,
                focus: true,
            })
        };
        assert_eq!(join(pane(1), pane(2)), joins(P1, P2));
        assert_eq!(join(pane(1), None), joins(P1, P0));
        assert_eq!(join(None, pane(2)), joins(P0, P2));
        assert_eq!(join(pane(9), None), Err("can't find pane: %9".to_owned()));
        let both = join(pane(9), pane(8));
        assert_eq!(
            both,
            Err("can't find pane: %8".to_owned()),
            "the target first"
        );
    }

    fn swapping(target: Option<PaneRef>, source: SwapSource) -> Arrange {
        Arrange::Swap {
            target,
            source,
            focus: true,
        }
    }

    #[test]
    fn bindings_resolve_their_panes_before_running() {
        let (h, _rx) = three();
        let swaps = [
            (None, SwapSource::Next, P0, P1),
            (None, SwapSource::Previous, P0, P2),
            (None, SwapSource::Current, P0, P0),
            (Some(PaneRef::Id(P2)), SwapSource::Next, P2, P0),
            (Some(PaneRef::Id(P2)), SwapSource::Previous, P2, P1),
            (None, SwapSource::Pane(PaneRef::Id(P2)), P0, P2),
            (
                Some(PaneRef::Id(P1)),
                SwapSource::Pane(PaneRef::Id(P2)),
                P1,
                P2,
            ),
        ];
        for (target, source, pane, with) in swaps {
            let arrange = swapping(target.clone(), source.clone());
            let command = Command::SwapPane {
                pane,
                with,
                focus: true,
            };
            assert_eq!(
                arranged(&h, &arrange).ok(),
                Some(command),
                "{target:?} {source:?}"
            );
        }
        let at_window = Some(PaneRef::Window(WindowRef::Id(W0)));
        let select = Arrange::Layout {
            target: at_window,
            choice: LayoutChoice::Next,
        };
        let command = Command::SelectLayout {
            window: W0,
            choice: LayoutChoice::Next,
        };
        assert_eq!(arranged(&h, &select).ok(), Some(command));
        let rotation = Arrange::Rotate {
            target: Some(WindowRef::Id(W0)),
            down: true,
        };
        assert_eq!(arranged(&h, &rotation).ok(), Some(rotate(true)));
        let nowhere = PaneRef::Id(PaneId(9));
        for missing in [
            swapping(Some(nowhere.clone()), SwapSource::Current),
            swapping(None, SwapSource::Pane(nowhere)),
        ] {
            let result = arranged(&h, &missing);
            assert!(matches!(result, Err(CommandError::PaneNotFound(PaneId(9)))));
        }
        let missing = Arrange::Rotate {
            target: Some(WindowRef::Id(WindowId(9))),
            down: false,
        };
        let result = arranged(&h, &missing);
        assert!(matches!(
            result,
            Err(CommandError::WindowNotFound(WindowId(9)))
        ));
    }

    #[test]
    fn the_pane_beside_one_wraps_and_a_lone_pane_has_none() {
        let (h, _rx) = three();
        assert_eq!(h.state.pane_beside(P2, true).ok(), Some(P0));
        assert_eq!(h.state.pane_beside(P0, false).ok(), Some(P2));
        assert_eq!(h.state.pane_beside(P1, true).ok(), Some(P2));
        let result = h.state.pane_beside(PaneId(9), true);
        assert!(matches!(result, Err(CommandError::PaneNotFound(PaneId(9)))));
        let (h, _rx) = Harness::viewing(INPUT_BACKLOG);
        assert_eq!(h.state.pane_beside(P0, true).ok(), Some(P0));
        assert_eq!(h.state.pane_beside(P0, false).ok(), Some(P0));
    }

    const UNZOOM_DENIED: &str = "pane.zoom denied: this would unzoom a pane the agent did not create, which needs pane.zoom in [agents] allow";

    fn allow(h: &mut Harness, kinds: impl IntoIterator<Item = CommandKind>) {
        h.state.config.policy = Policy::with_dangerous(kinds, InputMode::OwnPanes);
    }

    /// A window `@1` of agent 7's, with two of its panes, as `(window, pane)`
    /// of the window and its first pane.
    fn agents_window(h: &mut Harness) -> (WindowId, PaneId) {
        let (window, pane) = h.agent_new_window(7);
        h.agent_split(7, pane.0);
        (window, pane)
    }

    #[test]
    fn an_agent_arranges_only_windows_it_made() {
        let (mut h, _rx) = Harness::viewing_agent_split();
        let mixed = h.run(agent(7), layout(LayoutChoice::Next));
        assert_eq!(denied_kind(&mixed), Some(CommandKind::WindowLayout));
        assert_eq!(preset(&h), None);

        let (window, _) = agents_window(&mut h);
        let own = Command::SelectLayout {
            window,
            choice: LayoutChoice::Next,
        };
        assert_eq!(h.run(agent(7), own).ok(), Some(Outcome::PanesArranged));

        allow(&mut h, [CommandKind::WindowLayout]);
        let allowed = h.run(agent(7), layout(LayoutChoice::Next));
        assert_eq!(allowed.ok(), Some(Outcome::PanesArranged));
        assert_eq!(preset(&h), Some(Preset::EvenHorizontal));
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
        assert_arranged(&h, [P2, P0, P1], (P2, Some(P0)));
    }

    #[test]
    fn an_agents_rotation_needs_focus() {
        let (mut h, _rx) = Harness::viewing_agent_split();
        let (window, pane) = agents_window(&mut h);
        let before = h.window_of(pane.0).layout.clone();
        let turn = rotate_in(window, false);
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

    #[test]
    fn an_agents_swap_of_a_pane_with_itself_is_checked_as_its_unzoom_alone() {
        let (mut h, _rx) = Harness::viewing_agent_split();
        let own = h.run(agent(7), swap(P1, P1, true));
        assert_eq!(own.ok(), Some(Outcome::PanesArranged));
        assert_eq!(h.focus_of(0), (P0, None));

        zoom(&mut h);
        let before = h.window_of(0).layout.clone();
        let zoomed = h.run(agent(7), swap(P1, P1, true));
        assert_eq!(denied_kind(&zoomed), Some(CommandKind::ZoomPane));
        assert_eq!(zoomed.unwrap_err().to_string(), UNZOOM_DENIED);
        assert!(h.window_of(0).zoomed);

        allow(&mut h, [CommandKind::ZoomPane]);
        assert_only_unzooms(&mut h, agent(7), &swap(P1, P1, true), &before);
    }
}
