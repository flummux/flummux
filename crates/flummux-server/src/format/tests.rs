//! Tests of the format engine.

use flummux_protocol::Size;

use super::*;
use crate::command::{PaneRow, SessionRow, WindowRow};
use crate::model::{PaneId, SessionId, WindowId};

pub(super) fn sample() -> PaneRow {
    PaneRow {
        window: WindowRow {
            session: SessionRow {
                id: SessionId(1),
                name: "work".into(),
                windows: 2,
                attached: 1,
            },
            id: WindowId(3),
            index: 2,
            name: "vim".into(),
            active: true,
            last: false,
            zoomed: true,
            panes: 3,
            size: Size { cols: 80, rows: 24 },
        },
        id: PaneId(5),
        index: 1,
        active: true,
        size: Size { cols: 40, rows: 23 },
        command: Some("vim".into()),
        pid: Some(4242),
        history: 7,
        title: "t\x1b".into(),
        owner: None,
    }
}

/// The expansion of `text` against [`sample`], or the text of the error
/// that parsing or expanding it gives.
fn expand(text: &str, scope: Scope) -> Result<String, String> {
    let format = Format::parse(text, scope, "list-panes").map_err(|error| error.to_string())?;
    let mut out = String::new();
    format
        .expand_text(&Context { row: &sample() }, &mut out)
        .map_err(|error| error.to_string())?;
    Ok(out)
}

#[test]
fn variables_expand() {
    assert_eq!(
        expand(
            "#{session_name}:#{window_index}.#{pane_index} #{pane_id}",
            Scope::Pane
        ),
        Ok("work:2.1 %5".into())
    );
}

#[test]
fn a_format_uses_only_the_variables_it_names() {
    let format = Format::parse("#{pane_id} pane_pid ##{pane_index}", Scope::Pane, "x");
    let format = format.unwrap();
    assert!(format.uses(Variable::PaneId));
    assert!(
        !format.uses(Variable::PanePid),
        "literal text is no variable"
    );
    assert!(!format.uses(Variable::PaneIndex), "## is a literal #");
}

#[test]
fn every_variable_has_its_value() {
    let expected = [
        ("session_name", "work"),
        ("session_id", "$1"),
        ("session_windows", "2"),
        ("session_attached", "1"),
        ("window_index", "2"),
        ("window_id", "@3"),
        ("window_name", "vim"),
        ("window_active", "1"),
        ("window_flags", "*Z"),
        ("window_panes", "3"),
        ("window_width", "80"),
        ("window_height", "24"),
        ("window_zoomed_flag", "1"),
        ("pane_id", "%5"),
        ("pane_index", "1"),
        ("pane_active", "1"),
        ("pane_width", "40"),
        ("pane_height", "23"),
        ("pane_current_command", "vim"),
        ("pane_pid", "4242"),
        ("pane_title", "t\\033"),
        ("history_size", "7"),
    ];
    assert_eq!(expected.len(), Variable::ALL.len());
    for (name, value) in expected {
        assert_eq!(
            expand(&format!("#{{{name}}}"), Scope::Pane),
            Ok(value.into()),
            "{name}"
        );
    }
}

#[test]
fn a_double_hash_is_one_hash() {
    assert_eq!(
        expand("##{session_name} 100##", Scope::Session),
        Ok("#{session_name} 100#".into())
    );
}

#[test]
fn what_is_not_supported_is_named() {
    let error = |text: &str| expand(text, Scope::Pane).unwrap_err();
    assert_eq!(error("a#{session_name"), "unclosed #{ in format");
    assert_eq!(error("#{nope}"), "unknown format variable: nope");
    assert_eq!(
        error("#{=5:session_name}"),
        "not supported in a format: #{=5:session_name}"
    );
    assert_eq!(error("#{}"), "not supported in a format: #{}");
    assert_eq!(error("#(date)"), "not supported in a format: #(");
    assert_eq!(error("50#"), "format ends with a lone #; write ## for a #");
}

#[test]
fn a_variable_the_listing_cannot_answer_is_refused() {
    let parsed = Format::parse("#{pane_id}", Scope::Session, "list-sessions");
    assert_eq!(
        parsed.unwrap_err().to_string(),
        "format variable pane_id is not available in list-sessions"
    );
    assert!(Format::parse("#{session_name}", Scope::Pane, "list-panes").is_ok());
}

#[test]
fn a_window_variable_is_refused_in_list_sessions() {
    let parsed = Format::parse("#{window_name}", Scope::Session, "list-sessions");
    assert_eq!(
        parsed.unwrap_err().to_string(),
        "format variable window_name is not available in list-sessions"
    );
    assert!(Format::parse("#{window_name}", Scope::Window, "list-windows").is_ok());
}

#[test]
fn a_format_is_bounded() {
    let longest = "x".repeat(MAX_FORMAT_BYTES);
    assert!(Format::parse(&longest, Scope::Session, "list-sessions").is_ok());
    let longer = "x".repeat(MAX_FORMAT_BYTES + 1);
    assert_eq!(
        Format::parse(&longer, Scope::Session, "list-sessions")
            .unwrap_err()
            .to_string(),
        "format too long: 1025 bytes, at most 1024"
    );
}

#[test]
fn control_characters_in_values_are_escaped() {
    let mut row = sample();
    row.command = Some("a\x1b[31mb\nc\u{9b}d\\012é".into());
    let mut out = String::new();
    Format::parse("#{pane_current_command}", Scope::Pane, "list-panes")
        .unwrap()
        .expand_text(&Context { row: &row }, &mut out)
        .unwrap();
    assert_eq!(out, "a\\033[31mb\\012c\\302\\233d\\134012é");
}

#[test]
fn literal_text_is_not_escaped() {
    assert_eq!(expand("a\tb", Scope::Session), Ok("a\tb".into()));
}

#[test]
fn values_a_pane_cannot_give_are_empty() {
    let mut row = sample();
    (row.command, row.pid) = (None, None);
    let mut out = String::new();
    Format::parse(
        "[#{pane_current_command}][#{pane_pid}]",
        Scope::Pane,
        "list-panes",
    )
    .unwrap()
    .expand_text(&Context { row: &row }, &mut out)
        .unwrap();
    assert_eq!(out, "[][]");
}

#[test]
fn a_window_that_is_last_and_not_active_is_flagged() {
    let mut row = sample();
    (row.window.active, row.window.last, row.window.zoomed) = (false, true, false);
    let mut out = String::new();
    Format::parse("#{window_flags}", Scope::Pane, "list-panes")
        .unwrap()
        .expand_text(&Context { row: &row }, &mut out)
        .unwrap();
    assert_eq!(out, "-");
}

#[test]
fn no_short_string_panics_the_parser() {
    const ALPHABET: [char; 11] = ['#', '{', '}', '?', '=', '(', ')', ':', ',', 'a', '_'];
    const LONGEST: usize = 5;
    let mut count = 0;
    let mut level = vec![String::new()];
    for length in 0..=LONGEST {
        for text in &level {
            count += 1;
            let _ = Format::parse(text, Scope::Pane, "list-panes");
        }
        if length < LONGEST {
            level = level
                .iter()
                .flat_map(|prefix| ALPHABET.iter().map(move |c| format!("{prefix}{c}")))
                .collect();
        }
    }
    assert_eq!(count, 1 + 11 + 121 + 1331 + 14641 + 161_051);
}

#[test]
fn aliases_stand_for_their_variables() {
    assert_eq!(
        expand("#S:#I.#P #D #W#F #T", Scope::Pane),
        Ok("work:2.1 %5 vim*Z t\\033".into())
    );
    assert_eq!(
        Format::parse("#P", Scope::Session, "list-sessions")
            .unwrap_err()
            .to_string(),
        "format variable pane_index is not available in list-sessions"
    );
}

#[test]
fn escapes_and_stray_delimiters() {
    assert_eq!(expand("#,#}##a,b}c", Scope::Pane), Ok(",}#a,b}c".into()));
}

#[test]
fn unknown_sequences_say_how_to_write_a_hash() {
    let error = |text: &str| expand(text, Scope::Pane).unwrap_err();
    assert_eq!(
        error("PR #29"),
        "unknown format sequence #2: write ## for a #"
    );
    assert_eq!(error("#H"), "not supported in a format: #H");
    assert_eq!(error("#h"), "not supported in a format: #h");
}

#[test]
fn an_expansion_past_its_bytes_fails_whole() {
    let mut row = sample();
    row.title = "x".repeat(1024);
    let format = Format::parse(&"#T".repeat(512), Scope::Pane, "list-panes").unwrap();
    let mut out = String::new();
    let error = format
        .expand_text(&Context { row: &row }, &mut out)
        .unwrap_err();
    assert_eq!(error.to_string(), "format expands to more than 65536 bytes");
}

#[test]
fn conditionals_choose_their_branch() {
    let cases = [
        ("#{?pane_active,yes,no}", "yes"),
        ("#{?pane_pid,a,b}", "b"),
        ("#{?#{==:#S,work},w,o}", "w"),
        ("#{?#{==:a,b},1,#{==:a,a},2,3}", "2"),
        ("#{?#{==:a,b},1}", ""),
        ("#{?pane_active,a#,b,c}", "a,b"),
        ("#{?pane_active,#{pane_id},}", "%5"),
        (
            "#{==:a,b}#{!=:a,b}#{<:a,b}#{>=:b,a}#{<=:a,a}#{>:a,b}",
            "011110",
        ),
        ("#{<:10,9}", "1"),
        ("#{||:0,,1}#{&&:1,0}#{!:0}#{!!:x}", "1011"),
    ];
    let mut row = sample();
    row.pid = None;
    for (text, expected) in cases {
        let format = Format::parse(text, Scope::Pane, "list-panes").unwrap();
        let mut out = String::new();
        format
            .expand_text(&Context { row: &row }, &mut out)
            .unwrap();
        assert_eq!(out, expected, "{text}");
    }
}

#[test]
fn malformed_conditionals_and_comparisons_are_named() {
    let error = |text: &str| expand(text, Scope::Pane).unwrap_err();
    assert_eq!(error("#{?,x,y}"), "a conditional #{?...} needs a condition");
    assert_eq!(
        error("#{?pane_active}"),
        "#{?} takes a condition and a value, given 1"
    );
    assert_eq!(error("#{==:a}"), "#{==:} takes 2 values, given 1");
    assert_eq!(error("#{!:a,b}"), "#{!:} takes 1 value, given 2");
    assert_eq!(error("#{?nope,a,b}"), "unknown format variable: nope");
    assert_eq!(error("#{?pane_active,a"), "unclosed #{ in format");
    assert_eq!(
        Format::parse("#{?pane_active,a,b}", Scope::Session, "list-sessions")
            .unwrap_err()
            .to_string(),
        "format variable pane_active is not available in list-sessions"
    );
}

#[test]
fn nesting_is_bounded() {
    let nested = |n: usize| format!("{}x{}", "#{?pane_active,".repeat(n), "}".repeat(n));
    assert!(Format::parse(&nested(16), Scope::Pane, "x").is_ok());
    assert_eq!(
        Format::parse(&nested(17), Scope::Pane, "x")
            .unwrap_err()
            .to_string(),
        "format nested more than 16 deep"
    );
}

#[test]
fn a_format_uses_what_its_branches_name() {
    let format = Format::parse(
        "#{?pane_active,#{pane_current_command},}",
        Scope::Pane,
        "x",
    )
    .unwrap();
    assert!(format.uses(Variable::PaneCurrentCommand));
}

#[test]
fn styles_are_written_back_in_text() {
    assert_eq!(
        expand("#[fg=red]#S#[default]", Scope::Pane),
        Ok("#[fg=red]work#[default]".into())
    );
    assert_eq!(
        expand("#[fg=#{?pane_active,red,blue}]x", Scope::Pane),
        Ok("#[fg=red]x".into())
    );
    assert_eq!(
        expand("#{?pane_active,#[fg=white#,bg=red],#[fg=red]}x", Scope::Pane),
        Ok("#[fg=white,bg=red]x".into())
    );
}

#[test]
fn bad_styles_are_named() {
    let error = |text: &str| expand(text, Scope::Pane).unwrap_err();
    assert_eq!(
        error("#[blod]"),
        "invalid style in format: unknown style \"blod\""
    );
    assert_eq!(error("#[fg=red"), "unclosed #[ in format");
    assert_eq!(
        error("#[fg=#{?pane_active,nope,red}]x"),
        "invalid style #[fg=nope]: unknown colour \"nope\""
    );
}

#[test]
fn a_value_is_never_read_as_a_format() {
    let mut row = sample();
    row.title = "#[fg=red]#{pane_id}#(id)".into();
    let mut out = String::new();
    Format::parse("#T", Scope::Pane, "x")
        .unwrap()
        .expand_text(&Context { row: &row }, &mut out)
        .unwrap();
    assert_eq!(out, "#[fg=red]#{pane_id}#(id)");
}

#[test]
fn a_style_expanded_from_a_value_is_escaped_in_text() {
    let mut row = sample();
    row.title = "red\nbold".into();
    let mut out = String::new();
    Format::parse("#[fg=#T]x", Scope::Pane, "x")
        .unwrap()
        .expand_text(&Context { row: &row }, &mut out)
        .unwrap();
    assert_eq!(out, "#[fg=red\\012bold]x");
    row.title = "\x1b".into();
    let error = Format::parse("#[fg=#T]x", Scope::Pane, "x")
        .unwrap()
        .expand_text(&Context { row: &row }, &mut out)
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "invalid style #[fg=\\033]: unknown colour \"\\033\""
    );
}
