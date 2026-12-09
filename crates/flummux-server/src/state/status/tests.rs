use flummux_config::Status;
use flummux_protocol::ServerMessage;

use super::*;
use crate::command::{Axis, Command, WindowTarget};
use crate::format::{MAX_STEPS, Span};
use crate::model::{PaneId, WindowId};
use crate::state::harness::{Harness, drain, human};

fn text(spans: &[Span]) -> String {
    spans.iter().map(|span| span.text.as_str()).collect()
}

fn line_of(h: &Harness) -> StatusLine {
    h.state.status_line(SessionId(0)).unwrap()
}

fn entries(line: &StatusLine) -> Vec<String> {
    line.windows.iter().map(|entry| text(entry)).collect()
}

/// The names of session `$0`'s windows, by index.
fn names(h: &Harness) -> Vec<String> {
    let mut windows: Vec<_> = h.session(0).windows.values().collect();
    windows.sort_by_key(|window| window.index);
    windows.iter().map(|window| window.name.clone()).collect()
}

#[test]
fn the_default_bar_names_the_session_and_its_window() {
    let (h, _rx) = Harness::viewing_options(|_| {});
    let line = line_of(&h);
    assert_eq!(text(&line.left), "[a] ");
    let [name] = &names(&h)[..] else {
        panic!("one window");
    };
    assert_eq!(entries(&line), [format!("0:{name}*")]);
    assert_eq!(line.current, Some(0));
}

#[test]
fn windows_are_listed_by_index_with_the_current_one_marked() {
    let (mut h, _rx) = Harness::viewing_options(|o| {
        o.window_status_current_format = "<#I>".into();
    });
    h.new_window(0, false);
    h.new_window(0, false);
    let select = Command::SelectWindow {
        session: SessionId(0),
        target: WindowTarget::Index(1),
    };
    h.run(human(1), select).unwrap();
    let names = names(&h);
    let line = line_of(&h);
    assert_eq!(
        entries(&line),
        [
            format!("0:{}-", names[0]),
            "<1>".to_owned(),
            format!("2:{} ", names[2])
        ]
    );
    assert_eq!(line.current, Some(1));
}

#[test]
fn left_and_right_use_the_active_pane() {
    let (mut h, _rx) = Harness::viewing_options(|o| {
        o.status_left = "#{pane_id}<".into();
        o.status_right = "#{pane_id}".into();
    });
    h.split(0, Axis::LeftRight, true);
    let line = line_of(&h);
    assert_eq!(text(&line.left), "%1<");
    assert_eq!(text(&line.right), "%1");
}

#[test]
fn a_title_with_format_characters_is_drawn_as_text() {
    let (mut h, _rx) = Harness::viewing_options(|o| o.status_right = "#T".into());
    h.state
        .pane_output(PaneId(0), b"\x1b]2;#[fg=red]#{pane_id}\x07");
    let line = line_of(&h);
    assert_eq!(text(&line.right), "#[fg=red]#{pane_id}");
    let style = h.state.config.status.style;
    assert!(line.right.iter().all(|span| span.style == style));
}

#[test]
fn a_failed_part_shows_its_error() {
    let (h, _rx) = Harness::viewing_config(|c| {
        c.user_options.insert("x".into(), "#{E:@x}".into());
        c.options.status_left = "#{E:@x}".into();
    });
    let line = line_of(&h);
    assert_eq!(text(&line.left), "E: expansions nested more than 8 deep");
    assert_eq!(line.left[0].style, h.state.config.status.style);
    assert_eq!(text(&line.separator), " ");
}

#[test]
fn the_parts_share_one_budget() {
    let (mut h, _rx) = Harness::viewing_config(|c| {
        c.user_options.insert("a".into(), "#{E:@b}".repeat(140));
        c.user_options.insert("b".into(), "#{E:@c}".repeat(140));
        c.user_options.insert("c".into(), String::new());
        for format in [
            &mut c.options.status_left,
            &mut c.options.window_status_format,
            &mut c.options.window_status_current_format,
        ] {
            *format = "#{E:@a}".into();
        }
        c.options.status_right = "right".into();
    });
    h.new_window(0, false);
    h.new_window(0, false);
    let line = line_of(&h);
    let one = format!("format takes more than {MAX_STEPS} steps to expand");
    assert_eq!(text(&line.left), one);
    assert_eq!(entries(&line), [one.clone(), one.clone(), one]);
    let spent = "format expansions take more steps together than their budget";
    assert_eq!(text(&line.separator), spent);
    assert_eq!(text(&line.right), spent);
}

#[test]
fn the_bar_is_off_with_status_off() {
    let (h, _rx) = Harness::viewing_options(|o| o.status = Status::Off);
    assert_eq!(h.state.status_line(SessionId(0)), None);
}

#[test]
fn a_command_marks_the_bar_stale_and_a_rename_redraws_it() {
    let (mut h, mut rx) = Harness::viewing_options(|_| {});
    h.state.render_dirty();
    drain(&mut rx);
    let rename = Command::RenameWindow {
        window: WindowId(0),
        name: "renamed".into(),
    };
    h.run(human(1), rename).unwrap();
    assert!(h.state.status.stale);
    h.state.render_dirty();
    assert!(!h.state.status.stale);
    assert_eq!(
        entries(&h.state.status.lines[&SessionId(0)]),
        ["0:renamed*"]
    );
    let sent = drain(&mut rx);
    assert!(
        sent.iter().any(|m| matches!(m, ServerMessage::Frame(_))),
        "{sent:?}"
    );
}

#[test]
fn a_detached_session_keeps_no_line() {
    let (mut h, _rx) = Harness::viewing_options(|_| {});
    h.state.render_dirty();
    assert!(h.state.status.lines.contains_key(&SessionId(0)));
    h.detach(1);
    h.state.render_dirty();
    assert!(h.state.status.lines.is_empty());
}
