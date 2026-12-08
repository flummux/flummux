//! The confirmation prompt as a person sees it: its lines wrap so that no
//! character is lost and a space at a break shows, and a prompt that needs
//! more rows than the screen has is denied rather than cut.

use flummux_protocol::SplitAxis;

use super::*;

/// A screen whose prompt has 30 columns of text, and rows enough for the
/// prompt below and no more.
const SNUG: Size = Size { cols: 36, rows: 7 };

/// How the agent hears that its split's prompt did not fit.
const SPLIT_NO_ROOM: &str = "pane.split denied: the prompt does not fit the user's screen";

/// A split of `%0` that runs `sh -c {script}`.
fn split_running(script: &str) -> AgentRequest {
    AgentRequest::SplitPane {
        pane: Some(0),
        axis: SplitAxis::LeftRight,
        command: Some(vec!["sh".into(), "-c".into(), script.into()]),
        cwd: None,
        focus: false,
    }
}

/// The scene under `request = ["pane.split"]` with the person's screen at
/// `size`, after agent 0 asked to split `%0` running `sh -c {script}`.
fn asking_to_split(size: Size, script: &str) -> Scene {
    let mut s = Scene::new("request = [\"pane.split\"]");
    s.wire.request(PERSON, ClientMessage::Resize(size));
    s.wire.state.render_dirty();
    s.wire.queued(PERSON);
    s.send(AGENT, 1, split_running(script));
    s
}

/// The rows of text inside the prompt's frame as the person's screen of
/// `size` draws them, each without the blanks that pad it to the box's
/// width.
fn drawn_prompt(s: &mut Scene, size: Size) -> Vec<String> {
    s.wire.state.render_dirty();
    let mut screen = vec![vec![' '; usize::from(size.cols)]; usize::from(size.rows)];
    for msg in s.wire.queued(PERSON) {
        if let ServerMessage::Frame(update) = msg {
            for run in update.runs {
                for (n, cell) in run.cells.iter().enumerate() {
                    screen[usize::from(run.row)][usize::from(run.col) + n] = cell.ch;
                }
            }
        }
    }
    screen
        .into_iter()
        .filter_map(|row| {
            let row: String = row.into_iter().collect();
            let inside = row.split('│').nth(1)?;
            let text = inside.strip_prefix(' ')?;
            Some(text.trim_end().to_owned())
        })
        .collect()
}

#[test]
fn a_prompt_wraps_by_width_and_a_space_at_a_break_starts_the_next_row() {
    let heading = "An agent asks to run:";
    let first = "split-window %0 (zsh): runs \"s";
    let asked = "Asked by agent 0 test agent";
    let cases = [
        ("cd /var/log; rm -rf / tmp", " tmp\""),
        ("cd /var/log; rm -rf /tmp", "tmp\""),
    ];
    for (script, last) in cases {
        let mut s = asking_to_split(SNUG, script);
        let second = "h\" \"-c\" \"cd /var/log; rm -rf /";
        let rows = [heading, first, second, last, asked];
        assert_eq!(drawn_prompt(&mut s, SNUG), rows, "{script}");
        assert_eq!(s.replies(AGENT), []);
        s.answer(PERSON, b"n");
        let refused = "pane.split denied: the user refused it";
        assert_eq!(s.replies(AGENT), [denied(1, refused)]);
    }
}

#[test]
fn a_prompt_one_row_too_tall_for_the_screen_is_denied_not_cut() {
    let script = "cd /var/log; rm -rf / tmp";
    let short = Size {
        rows: SNUG.rows - 1,
        ..SNUG
    };
    let mut s = asking_to_split(short, script);
    assert_eq!(s.replies(AGENT), [denied(1, SPLIT_NO_ROOM)]);
    s.assert_no_prompt();
    assert!(!s.alive(1), "nothing ran");
}
