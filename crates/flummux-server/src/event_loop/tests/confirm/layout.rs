//! The confirmation prompt as a person sees it: its lines wrap so that no
//! character is lost and a space at a break shows, and a prompt that needs
//! more rows than the screen has, or that a row cannot show whole, is
//! denied rather than cut or marked.

use flummux_protocol::SplitAxis;

use super::*;

/// A screen whose prompt has 30 columns of text, and rows enough for the
/// prompt below and no more.
const SNUG: Size = Size { cols: 36, rows: 8 };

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

/// The rows of the person's screen of `size`, blank but for what they were
/// sent since the last look.
fn drawn_rows(s: &mut Scene, size: Size) -> Vec<String> {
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
    screen.into_iter().map(String::from_iter).collect()
}

/// The rows of text inside the prompt's frame as the person's screen of
/// `size` draws them, each without the blanks that pad it to the box's
/// width.
pub(super) fn drawn_prompt(s: &mut Scene, size: Size) -> Vec<String> {
    drawn_rows(s, size)
        .iter()
        .filter_map(|row| {
            let inside = row.split('│').nth(1)?;
            let text = inside.strip_prefix(' ')?;
            Some(text.trim_end().to_owned())
        })
        .collect()
}

#[test]
fn a_prompt_wraps_by_width_and_a_space_at_a_break_starts_the_next_row() {
    let heading = "An agent asks to run:";
    let first = "split-window %0 (zsh) with a n";
    let second = "ew pane to the right: runs \"sh";
    let asked = "Asked by agent 0 test agent";
    let cases = [
        ("cd /var/logs; rm -rf / tmp", " tmp\""),
        ("cd /var/logs; rm -rf /tmp", "tmp\""),
    ];
    for (script, last) in cases {
        let mut s = asking_to_split(SNUG, script);
        let third = "\" \"-c\" \"cd /var/logs; rm -rf /";
        let rows = [heading, first, second, third, last, asked];
        assert_eq!(drawn_prompt(&mut s, SNUG), rows, "{script}");
        assert_eq!(s.replies(AGENT), []);
        s.answer(PERSON, b"n");
        let refused = "pane.split denied: the user refused it";
        assert_eq!(s.replies(AGENT), [denied(1, refused)]);
    }
}

#[test]
fn a_prompt_is_at_its_configured_position_or_centred_when_too_tall_for_it() {
    let toml = format!("[options.prompt]\nposition = \"bottom-right\"\n[agents]\n{REQUEST_KILL}\n");
    for (rows, edges) in [(24, (18, 46, 79)), (5, (0, 23, 56))] {
        let mut s = Scene::configured(&toml);
        let size = Size { rows, ..BIG };
        s.wire.request(PERSON, ClientMessage::Resize(size));
        s.send(AGENT, 1, kill(0));
        let drawn = drawn_rows(&mut s, size);
        let top = drawn.iter().enumerate().find_map(|(n, row)| {
            let col = |corner| row.chars().position(|ch| ch == corner);
            Some((n, col('╭')?, col('╮')?))
        });
        assert_eq!(top, Some(edges), "{drawn:#?}");
        s.answer(PERSON, b"y");
        s.assert_settled(done(1), false);
    }
}

#[test]
fn a_prompt_one_row_too_tall_for_the_screen_is_denied_not_cut() {
    let script = "cd /var/logs; rm -rf / tmp";
    let short = Size {
        rows: SNUG.rows - 1,
        ..SNUG
    };
    let mut s = asking_to_split(short, script);
    assert_eq!(s.replies(AGENT), [denied(1, SPLIT_NO_ROOM)]);
    s.assert_no_prompt();
    assert!(!s.alive(1), "nothing ran");
}

/// How the agent hears that its split's prompt could not show it whole on
/// any screen.
const SPLIT_TOO_LONG: &str = "pane.split denied: too long to show the user in a prompt";

#[test]
fn a_prompt_too_narrow_for_a_wide_character_is_denied_not_marked() {
    let narrow = Size { cols: 7, rows: 256 };
    let mut s = asking_to_split(narrow, "/\u{4e2d}.toml");
    assert_eq!(s.replies(AGENT), [denied(1, SPLIT_NO_ROOM)]);
    s.assert_no_prompt();
    assert!(!s.alive(1), "nothing ran");
}

#[test]
fn a_prompt_narrowed_past_a_wide_character_is_denied() {
    let mut s = asking_to_split(SNUG, "/\u{4e2d}.toml");
    assert_eq!(s.replies(AGENT), [], "it shows whole at first");
    let narrow = Size { cols: 7, rows: 256 };
    s.wire.request(PERSON, ClientMessage::Resize(narrow));
    assert_eq!(s.replies(AGENT), [denied(1, SPLIT_NO_ROOM)]);
    s.assert_no_prompt();
}

#[test]
fn more_combining_marks_than_a_cell_holds_are_too_long_to_show() {
    let script = format!("a{};id\r", "\u{301}".repeat(600));
    let wide = Size {
        cols: 200,
        rows: 60,
    };
    let mut s = asking_to_split(wide, &script);
    assert_eq!(s.replies(AGENT), [denied(1, SPLIT_TOO_LONG)]);
    s.assert_no_prompt();
}
