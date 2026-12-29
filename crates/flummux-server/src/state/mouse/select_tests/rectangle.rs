//! Selecting with the mouse while copy mode's rectangle setting is on.

use super::{DRAG, PRESS, RELEASE, act, enter, mouse, newest};
use crate::state::harness::{P0, human, side_by_side};
use crate::testing::config_from;

#[test]
fn a_drag_from_past_a_short_rows_text_copies_the_rectangle_drawn() {
    for (keys, plain) in [("vi", "b\nabcdefgh"), ("emacs", "\nabcdefgh")] {
        for (setting, copied) in [("rectangle-on", "\ngh"), ("rectangle-off", plain)] {
            let (mut h, _rx) = side_by_side();
            let config = format!("[options]\nmouse = true\nmode-keys = \"{keys}\"");
            h.state.apply_config(config_from(&config));
            h.state.pane_output(P0, b"abcdefgh\r\nab\r\nabcdefgh");
            h.run(human(1), enter(P0)).unwrap();
            h.run(human(1), act(P0, setting)).unwrap();
            let cursor = |h: &super::Harness| h.pane(0).copy.as_ref().unwrap().cursor();
            let before = cursor(&h);
            mouse(&mut h, PRESS, 6, 1);
            assert_eq!(cursor(&h), before, "a press alone moves nothing");
            mouse(&mut h, DRAG, 9, 2);
            mouse(&mut h, RELEASE, 9, 2);
            assert_eq!(newest(&h).as_deref(), Some(copied), "{keys}, {setting}");
        }
    }
}
