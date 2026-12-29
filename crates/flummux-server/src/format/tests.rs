//! Tests of the format engine.

use std::collections::BTreeMap;

use flummux_protocol::{Attrs, Color, Size, Style};

use super::*;
use crate::clock::MANUAL_START;
use crate::command::{AgentRow, PaneRow, SessionRow, WindowRow};
use crate::model::{AgentState, PaneExit, PaneId, SessionId, WindowId};
use crate::render::MESSAGE_STYLE;

pub(super) fn sample() -> PaneRow {
    PaneRow {
        window: WindowRow {
            session: SessionRow {
                id: SessionId(1),
                name: "work".into(),
                windows: 2,
                attached: 1,
                activity: 1_700_000_000,
            },
            id: WindowId(3),
            index: 2,
            name: "vim".into(),
            active: true,
            last: false,
            zoomed: true,
            highlighted: false,
            panes: 3,
            size: Size { cols: 80, rows: 24 },
            agent_state: Some(AgentState::Working),
        },
        id: PaneId(5),
        index: 1,
        active: true,
        size: Size { cols: 40, rows: 23 },
        command: Some("vim".into()),
        path: Some("/srv/www".into()),
        pid: Some(4242),
        history: 7,
        title: "t\x1b".into(),
        owner: None,
        agent: Some(AgentRow {
            label: "claude".into(),
            state: AgentState::Waiting,
            since: 1_700_000_100,
        }),
        exit: None,
    }
}

/// The expansion of `text` against [`sample`], or the text of the error
/// that parsing or expanding it gives.
fn expand(text: &str, scope: Scope) -> Result<String, String> {
    expand_in(text, scope, &sample(), &UserOptions::default())
}

/// The expansion of `text`, parsed for rows of `scope`, against `row` and
/// `user`, or the text of the error that parsing or expanding it gives.
fn expand_in(
    text: &str,
    scope: Scope,
    row: &dyn Fields,
    user: &UserOptions,
) -> Result<String, String> {
    expand_with(text, scope, row, UserValues::new(user, None))
}

/// The expansion of `text`, parsed for rows of `scope`, against `row` and
/// the values `user`, or the text of the error that parsing or expanding it
/// gives.
fn expand_with(
    text: &str,
    scope: Scope,
    row: &dyn Fields,
    user: UserValues<'_>,
) -> Result<String, String> {
    let format = Format::parse(text, scope, "list-panes").map_err(|error| error.to_string())?;
    expand_parsed(&format, row, user)
}

/// The expansion of `format` against `row` and the values `user`, or the
/// text of the error it gives.
pub(super) fn expand_parsed(
    format: &Format,
    row: &dyn Fields,
    user: UserValues<'_>,
) -> Result<String, String> {
    let mut out = String::new();
    format
        .expand_text(
            &Context {
                row,
                user,
                now: MANUAL_START,
            },
            &mut out,
            &mut one(),
        )
        .map_err(|error| error.to_string())?;
    Ok(out)
}

/// A row that answers as `row` does, on a host named `host`.
pub(super) struct Hosted<'r> {
    /// The row that answers everything but the host's name.
    pub(super) row: &'r dyn Fields,
    /// The host's name.
    pub(super) host: &'static str,
}

impl Fields for Hosted<'_> {
    fn value(&self, var: Variable) -> Option<Value<'_>> {
        self.row.value(var)
    }

    fn local_time(&self) -> Option<&LocalTime> {
        self.row.local_time()
    }

    fn job_output(&self, command: &str) -> Option<&str> {
        self.row.job_output(command)
    }

    fn host_name(&self) -> Cow<'_, str> {
        Cow::Borrowed(self.host)
    }
}

/// The expansion of `text`, parsed for rows of `scope`, against the
/// [`sample`] row of `scope` on a host named `host`, or the text of the
/// error it gives.
pub(super) fn hosted(text: &str, scope: Scope, host: &'static str) -> Result<String, String> {
    let pane = sample();
    let row: &dyn Fields = match scope {
        Scope::Session => &pane.window.session,
        Scope::Window => &pane.window,
        Scope::Pane => &pane,
    };
    expand_in(text, scope, &Hosted { row, host }, &UserOptions::default())
}

/// The budget of one expansion alone.
fn one() -> Budget {
    Budget::new(MAX_STEPS)
}

/// Expands `text`, a pane format, against [`sample`] and `user` three
/// times into one output, each spending from `budget`, and gives the output
/// and what each expansion returned.
pub(super) fn thrice(
    text: &str,
    user: &UserOptions,
    budget: &mut Budget,
) -> (String, Vec<Result<(), ExpandError>>) {
    let format = Format::parse(text, Scope::Pane, "x").unwrap();
    let row = sample();
    let ctx = Context {
        row: &row,
        user: UserValues::new(user, None),
        now: 0,
    };
    let mut out = String::new();
    let results = (0..3)
        .map(|_| format.expand_text(&ctx, &mut out, budget))
        .collect();
    (out, results)
}

/// What `text` expands to against `row`, which must succeed.
fn expanded(text: &str, row: &PaneRow) -> String {
    expand_in(text, Scope::Pane, row, &UserOptions::default()).unwrap()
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
        ("session_activity", "1700000000"),
        ("session_format", "0"),
        ("window_format", "0"),
        ("pane_format", "1"),
        ("window_index", "2"),
        ("window_id", "@3"),
        ("window_name", "vim"),
        ("window_active", "1"),
        ("window_flags", "*Z"),
        ("window_panes", "3"),
        ("window_width", "80"),
        ("window_height", "24"),
        ("window_zoomed_flag", "1"),
        ("window_highlight_flag", "0"),
        ("window_agent_state", "working"),
        ("pane_id", "%5"),
        ("pane_index", "1"),
        ("pane_active", "1"),
        ("pane_width", "40"),
        ("pane_height", "23"),
        ("pane_current_command", "vim"),
        ("pane_current_path", "/srv/www"),
        ("pane_pid", "4242"),
        ("pane_title", "t\\033"),
        ("history_size", "7"),
        ("pane_dead", "0"),
        ("pane_dead_status", ""),
        ("pane_dead_signal", ""),
        ("pane_agent", "claude"),
        ("pane_agent_state", "waiting"),
        ("pane_agent_since", "1700000100"),
    ];
    let expected: Vec<(&str, &str)> = expected
        .into_iter()
        .chain([("host", "box.example.org"), ("host_short", "box")])
        .collect();
    assert_eq!(expected.len(), Variable::ALL.len());
    let pane = sample();
    let row = Hosted {
        row: &pane,
        host: "box.example.org",
    };
    for (name, value) in expected {
        assert_eq!(
            expand_in(
                &format!("#{{{name}}}"),
                Scope::Pane,
                &row,
                &UserOptions::default()
            ),
            Ok(value.to_owned()),
            "{name}"
        );
    }
}

#[test]
fn the_dead_variables_say_how_a_pane_s_process_ended() {
    let cases = [
        (None, "0::"),
        (Some(PaneExit::Status(3)), "1:3:"),
        (Some(PaneExit::Signal(9)), "1::9"),
        (Some(PaneExit::Unknown), "1::"),
    ];
    let format = "#{pane_dead}:#{pane_dead_status}:#{pane_dead_signal}";
    for (exit, expected) in cases {
        let row = PaneRow { exit, ..sample() };
        let out = expand_in(format, Scope::Pane, &row, &UserOptions::default());
        assert_eq!(out, Ok(expected.into()), "{exit:?}");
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
        error("#{t:session_name}"),
        "not supported in a format: #{t:session_name}"
    );
    assert_eq!(error("#{}"), "not supported in a format: #{}");
    assert_eq!(error("#(date)"), "not supported in a format: #(");
    assert_eq!(error("50#"), "format ends with a lone #; write ## for a #");
}

#[test]
fn a_variable_the_listing_cannot_answer_is_refused() {
    for (name, scope, command) in [
        ("pane_id", Scope::Pane, "list-panes"),
        ("window_name", Scope::Window, "list-windows"),
    ] {
        let text = format!("#{{{name}}}");
        let parsed = Format::parse(&text, Scope::Session, "list-sessions");
        assert_eq!(
            parsed.unwrap_err().to_string(),
            format!("format variable {name} is not available in list-sessions")
        );
        assert!(Format::parse(&text, scope, command).is_ok());
    }
    assert!(Format::parse("#{session_name}", Scope::Pane, "list-panes").is_ok());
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
    row.path.clone_from(&row.command);
    for format in ["#{pane_current_command}", "#{pane_current_path}"] {
        assert_eq!(
            expanded(format, &row),
            "a\\033[31mb\\012c\\302\\233d\\134012é",
            "{format}"
        );
    }
}

#[test]
fn literal_text_is_not_escaped() {
    assert_eq!(expand("a\tb", Scope::Session), Ok("a\tb".into()));
}

#[test]
fn values_a_pane_cannot_give_are_empty() {
    let mut row = sample();
    (row.command, row.path, row.pid) = (None, None, None);
    assert_eq!(
        expanded(
            "[#{pane_current_command}][#{pane_current_path}][#{pane_pid}]",
            &row
        ),
        "[][][]"
    );
}

#[test]
fn a_window_that_is_last_and_not_active_is_flagged() {
    let mut row = sample();
    (row.window.active, row.window.last, row.window.zoomed) = (false, true, false);
    assert_eq!(expanded("#{window_flags}", &row), "-");
}

#[test]
fn window_flags_order_is_mark_highlight_zoom() {
    let mut row = sample();
    let flags = "#{window_flags} #{window_highlight_flag}";
    (row.window.active, row.window.last, row.window.highlighted) = (false, true, true);
    assert_eq!(expanded(flags, &row), "-^Z 1");
    (row.window.last, row.window.zoomed) = (false, false);
    assert_eq!(expanded(flags, &row), "^ 1");
}

#[test]
fn no_short_string_panics_the_parser_or_the_expander() {
    const ALPHABET: [char; 18] = [
        '#', '{', '}', '[', ']', '?', ',', ':', '=', '!', '<', '|', '&', '@', 'E', 'S', 'a', 'é',
    ];
    const LONGEST: usize = 4;
    let (row, user) = (sample(), options());
    let mut count = 0;
    let mut level = vec![String::new()];
    for length in 0..=LONGEST {
        for text in &level {
            count += 1;
            if let Ok(format) = Format::parse(text, Scope::Pane, "list-panes") {
                let _ = format.expand_text(
                    &Context {
                        row: &row,
                        user: UserValues::new(&user, None),
                        now: 0,
                    },
                    &mut String::new(),
                    &mut one(),
                );
            }
        }
        if length < LONGEST {
            level = level
                .iter()
                .flat_map(|prefix| ALPHABET.iter().map(move |c| format!("{prefix}{c}")))
                .collect();
        }
    }
    assert_eq!(count, 1 + 18 + 18 * 18 + 18 * 18 * 18 + 18 * 18 * 18 * 18);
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
}

#[test]
fn an_expansion_past_its_bytes_fails_whole() {
    let mut row = sample();
    row.title = "x".repeat(1024);
    let format = Format::parse(&"#T".repeat(512), Scope::Pane, "list-panes").unwrap();
    let mut out = String::new();
    let user = UserOptions::default();
    let error = format
        .expand_text(
            &Context {
                row: &row,
                user: UserValues::new(&user, None),
                now: 0,
            },
            &mut out,
            &mut one(),
        )
        .unwrap_err();
    assert_eq!(error.to_string(), "format expands to more than 65536 bytes");
    assert_eq!(out, "");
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
        assert_eq!(expanded(text, &row), expected, "{text}");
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
    let format =
        Format::parse("#{?pane_active,#{pane_current_command},}", Scope::Pane, "x").unwrap();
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
        expand(
            "#{?pane_active,#[fg=white#,bg=red],#[fg=red]}x",
            Scope::Pane
        ),
        Ok("#[fg=white,bg=red]x".into())
    );
}

#[test]
fn a_printed_style_reads_back_as_the_same_style() {
    for (text, printed) in [
        ("#[fg=##89b4fa]x", "#[fg=##89b4fa]x"),
        ("#[fg=#{?pane_active,##89b4fa,red}]x", "#[fg=##89b4fa]x"),
        ("#[fg=red\tbold]x", "#[fg=red bold]x"),
        ("#[fg=red]#S#[default]", "#[fg=red]work#[default]"),
    ] {
        assert_eq!(
            expand(text, Scope::Pane),
            Ok(printed.to_owned()),
            "{text:?}"
        );
        assert_eq!(
            expand(printed, Scope::Pane),
            Ok(printed.to_owned()),
            "{printed:?}"
        );
    }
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
fn a_style_never_reads_a_text_value() {
    let mut row = sample();
    row.title = "red,bg=blue".into();
    let user = user_options(&[("p", "#T")]);
    let error = |text: &str| expand_in(text, Scope::Pane, &row, &user).unwrap_err();
    let refused = "#{pane_title} is text, which a style cannot hold";
    assert_eq!(error("#[fg=#{pane_title}]x"), refused);
    assert_eq!(error("#[fg=#T]x"), refused);
    assert_eq!(error("#[fg=#{?pane_active,#T,red}]x"), refused);
    assert_eq!(error("#[fg=#{E:@p}]x"), refused);
    assert_eq!(
        error("#[fg=#{pane_current_path}]x"),
        "#{pane_current_path} is text, which a style cannot hold"
    );
    assert_eq!(
        expand_in(
            "#[fg=#{?#{==:#T,red#,bg=blue},red,blue}]x",
            Scope::Pane,
            &row,
            &user
        ),
        Ok("#[fg=red]x".into())
    );
    assert_eq!(
        expand_in("#[fg=colour#{pane_index}]x", Scope::Pane, &row, &user),
        Ok("#[fg=colour1]x".into())
    );
    let format = Format::parse("#[fg=#T]x", Scope::Pane, "x").unwrap();
    let styled = format.expand_styled(
        &Context {
            row: &row,
            user: UserValues::new(&user, None),
            now: 0,
        },
        MESSAGE_STYLE,
    );
    assert_eq!(
        styled.map_err(|error| error.to_string()),
        Err(refused.into())
    );
}

#[test]
fn a_hex_colour_in_a_style_doubles_its_hash() {
    let error = |text: &str| expand(text, Scope::Pane).unwrap_err();
    assert_eq!(
        error("#[fg=#89b4fa]x"),
        "unknown format sequence #8: write ## for a #"
    );
    assert_eq!(
        error("#[bg=#FFFFFF]x"),
        "#{window_flags} is text, which a style cannot hold"
    );
}

#[test]
fn a_value_is_never_read_as_a_format() {
    let mut row = sample();
    row.title = "#[fg=red]#{pane_id}#(id)".into();
    assert_eq!(expanded("#T", &row), "#[fg=red]#{pane_id}#(id)");
}

#[test]
fn a_style_expanded_from_a_user_option_prints_its_separators_as_spaces() {
    let expansion = |value: &str| {
        let user = user_options(&[("c", value)]);
        expand_in("#[fg=#{@c}]x", Scope::Pane, &sample(), &user)
    };
    assert_eq!(expansion("red\nbold"), Ok("#[fg=red bold]x".into()));
    assert_eq!(
        expansion("\x1b"),
        Err("invalid style #[fg=\\033]: unknown colour \"\\033\"".into())
    );
}

/// The user options of a configuration that holds each name and value of
/// `table`.
pub(crate) fn user_options(table: &[(&str, &str)]) -> UserOptions {
    let table = table
        .iter()
        .map(|&(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
    UserOptions::resolve(&table, &mut Reading::default()).unwrap()
}

/// The user options of the tests of `@` and `E:`.
fn options() -> UserOptions {
    user_options(&[
        ("accent", "#1e1e2e"),
        ("fmt", "#[fg=#{@accent}]#S"),
        ("flag", "0"),
        ("p", "#{pane_id}"),
        ("loop", "#{E:@loop}"),
    ])
}

#[test]
fn user_options_and_e_expand() {
    let cases = [
        ("#{@accent}", "#1e1e2e"),
        ("#{@nope}|", "|"),
        ("#{E:@fmt}", "#[fg=##1e1e2e]work"),
        ("#{?@flag,y,n}", "n"),
        ("#{?@accent,y,n}", "y"),
        ("#{E:@nope}|", "|"),
    ];
    for (text, expected) in cases {
        let expansion = expand_in(text, Scope::Pane, &sample(), &options());
        assert_eq!(expansion.as_deref(), Ok(expected), "{text}");
    }
}

#[test]
fn a_sessions_own_options_come_before_the_configs() {
    let config = options();
    let own: BTreeMap<String, String> = [
        ("accent", "red"),
        ("words", "red,bold,bg=blue"),
        ("flag", "1"),
        ("loop", ""),
        ("fmt", "#{pane_id}#(id)\x1b"),
    ]
    .map(|(name, value)| (name.to_owned(), value.to_owned()))
    .into();
    let cases = [
        ("#{@accent}", "red"),
        ("#[fg=#{@accent}]x", "#[fg=red]x"),
        ("#[fg=#{@words}]x", "#[fg=red,bold,bg=blue]x"),
        ("#{?@flag,y,n}", "y"),
        ("#{==:#{@accent},red}", "1"),
        ("#{=2:@accent}", "re"),
        ("[#{@loop}#{E:@loop}]", "[]"),
        ("#{@p}", "#{pane_id}"),
        ("#{@nope}#{E:@nope}|", "|"),
        ("#{@fmt}", "#{pane_id}#(id)\\033"),
        ("#{E:@fmt}", "#{pane_id}#(id)\\033"),
    ];
    for (text, expected) in cases {
        let user = UserValues::new(&config, Some(&own));
        let expansion = expand_with(text, Scope::Pane, &sample(), user);
        assert_eq!(expansion.as_deref(), Ok(expected), "{text}");
    }
}

#[test]
fn e_errors_are_named() {
    let error = |text: &str| expand_in(text, Scope::Pane, &sample(), &options()).unwrap_err();
    assert_eq!(
        error("#{E:@accent}"),
        "user option @accent is not a format: unknown format sequence #1: write ## for a #"
    );
    assert_eq!(error("#{E:@loop}"), "E: expansions nested more than 8 deep");
    assert_eq!(
        error("#{E:pane_title}"),
        "E: expands only user options, such as #{E:@name}: #{E:pane_title}"
    );
    assert_eq!(error("#{@a.b}"), "invalid user option name: @a.b");
    assert_eq!(error("#{E:@a.b}"), "invalid user option name: @a.b");
}

#[test]
fn logic_stops_at_the_operand_that_decides() {
    let expansion = |text: &str| expand_in(text, Scope::Pane, &sample(), &options());
    assert_eq!(expansion("#{||:1,#{E:@loop}}"), Ok("1".into()));
    assert_eq!(expansion("#{&&:0,#{E:@loop}}"), Ok("0".into()));
    assert_eq!(
        expansion("#{||:0,#{E:@loop}}"),
        Err("E: expansions nested more than 8 deep".into())
    );
}

/// User options where `a`, `b` and `c` each hold 100 `E:` references to the
/// next, so that `#{E:@a}` would take a million steps.
fn fan() -> UserOptions {
    let table = [
        ("a", "#{E:@b}".repeat(100)),
        ("b", "#{E:@c}".repeat(100)),
        ("c", "#{E:@d}".repeat(100)),
        ("d", "x".to_owned()),
    ]
    .map(|(name, value)| (name.to_owned(), value));
    UserOptions::resolve(&table.into_iter().collect(), &mut Reading::default()).unwrap()
}

#[test]
fn a_fan_of_e_references_runs_out_of_steps() {
    assert_eq!(
        expand_in("#{E:@a}", Scope::Pane, &sample(), &fan()),
        Err("format takes more than 16384 steps to expand".into())
    );
}

#[test]
fn expansions_share_a_budget_and_each_keeps_its_own_bound() {
    let (row, user) = (sample(), fan());
    let ctx = Context {
        row: &row,
        user: UserValues::new(&user, None),
        now: 0,
    };
    let (mut out, results) = thrice("#S#S", &user, &mut Budget::new(5));
    assert_eq!(results, [Ok(()), Ok(()), Err(ExpandError::BudgetSpent)]);
    assert_eq!(out, "work".repeat(4));
    let fanned = Format::parse("#{E:@a}", Scope::Pane, "x").unwrap();
    let mut budget = Budget::new(MAX_STEPS + 1);
    assert_eq!(
        fanned.expand_text(&ctx, &mut out, &mut budget),
        Err(ExpandError::TooManySteps)
    );
    assert_eq!(budget, Budget::new(1));
}

#[test]
fn an_e_expansion_in_a_narrower_row_leaves_what_it_cannot_answer_empty() {
    let row = sample().window.session;
    assert_eq!(
        expand_in("[#{E:@p}]", Scope::Session, &row, &options()),
        Ok("[]".into())
    );
}

#[test]
fn e_counts_as_using_every_variable() {
    let format = Format::parse("#{E:@p}", Scope::Pane, "x").unwrap();
    assert!(format.uses(Variable::PaneCurrentCommand));
    assert!(format.uses(Variable::PaneCurrentPath));
    let format = Format::parse("#{@p}#{?@p,a,b}", Scope::Pane, "x").unwrap();
    assert!(!format.uses(Variable::PaneCurrentCommand));
    assert!(!format.uses(Variable::PaneCurrentPath));
}

#[test]
fn reaches_follows_e_through_each_user_option_once() {
    let user = user_options(&[
        ("plain", "#S"),
        ("cmd", "#{=5:pane_current_command}"),
        ("via", "#{E:@cmd}"),
        ("loop", "#{E:@loop}"),
        ("ping", "#{E:@pong}"),
        ("pong", "#{E:@ping}"),
        ("accent", "#1e1e2e"),
    ]);
    let cases = [
        ("#{E:@plain}", false),
        ("#{E:@via}", true),
        ("#{?@via,#{E:@via},x}", true),
        ("#{@via}#{?@via,a,b}", false),
        ("#{E:@loop}#{E:@ping}", false),
        ("#{E:@accent}#{E:@nope}", false),
        ("#{pane_current_command}", true),
    ];
    for (text, reaches) in cases {
        let format = Format::parse(text, Scope::Pane, "x").unwrap();
        assert_eq!(
            format.reaches(Variable::PaneCurrentCommand, &user),
            reaches,
            "{text}"
        );
    }
    let fanned = Format::parse("#{E:@a}", Scope::Pane, "x").unwrap();
    assert!(!fanned.reaches(Variable::PaneCurrentCommand, &fan()));
}

#[test]
fn styled_expansion_gives_spans() {
    let base = MESSAGE_STYLE;
    let red = Style {
        fg: Color::Indexed(1),
        ..base
    };
    let bold = Style {
        attrs: Attrs::REVERSE | Attrs::BOLD,
        ..base
    };
    let span = |style, text: &str| Span {
        style,
        text: text.into(),
    };
    let styled = |text: &str, row: &PaneRow| {
        let format = Format::parse(text, Scope::Pane, "x").unwrap();
        let user = UserOptions::default();
        format.expand_styled(
            &Context {
                row,
                user: UserValues::new(&user, None),
                now: 0,
            },
            base,
        )
    };
    let format = "#[fg=red]#S#[default] x#{?pane_active,#[bold],}!";
    assert_eq!(
        styled(format, &sample()),
        Ok(vec![span(red, "work"), span(base, " x"), span(bold, "!")])
    );
    assert_eq!(
        styled("#[fg=red]#[default]a#[fg=red]", &sample()),
        Ok(vec![span(base, "a")])
    );
    let mut row = sample();
    row.title = "a\x1bb#[bold]".into();
    assert_eq!(styled("#T", &row), Ok(vec![span(base, "a\x1bb#[bold]")]));
    assert_eq!(
        styled(&"#T".repeat(512), &row).map(|spans| spans.len()),
        Ok(1)
    );
    row.title = "x".repeat(1024);
    assert_eq!(styled(&"#T".repeat(512), &row), Err(ExpandError::TooLarge));
}

#[test]
fn row_kind_variables_are_one_on_their_own_row_only() {
    let text = "#{session_format}#{window_format}#{pane_format}";
    let user = UserOptions::default();
    let pane = sample();
    let kinds = |row: &dyn Fields| expand_in(text, Scope::Pane, row, &user);
    assert_eq!(kinds(&pane.window.session), Ok("100".into()));
    assert_eq!(kinds(&pane.window), Ok("010".into()));
    assert_eq!(kinds(&pane), Ok("001".into()));
}

#[test]
fn styled_expansion_within_a_budget_takes_its_steps() {
    let format = Format::parse("#{session_name}", Scope::Pane, "x").unwrap();
    let (row, user) = (sample(), UserOptions::default());
    let ctx = Context {
        row: &row,
        user: UserValues::new(&user, None),
        now: 0,
    };
    let mut budget = one();
    let spans = format.expand_styled_within(&ctx, Style::DEFAULT, &mut budget);
    assert_eq!(spans, format.expand_styled(&ctx, Style::DEFAULT));
    assert_ne!(budget, one());
    let mut empty = Budget::new(0);
    assert_eq!(
        format.expand_styled_within(&ctx, Style::DEFAULT, &mut empty),
        Err(ExpandError::BudgetSpent)
    );
}

/// The plain expansion of `format` against `row`, with no user options.
pub(super) fn expand_plainly(format: &Format, row: &PaneRow) -> Result<String, ExpandError> {
    let user = UserOptions::default();
    format.expand_plain(&Context {
        row,
        user: UserValues::new(&user, None),
        now: 0,
    })
}

#[test]
fn a_plain_expansion_keeps_values_as_they_are() {
    let row = PaneRow {
        path: Some("/a b\\c\n#d".into()),
        ..sample()
    };
    let plain = |text| expand_plainly(&Format::parse(text, Scope::Pane, "x").unwrap(), &row);
    assert_eq!(
        plain("#{pane_current_path}/##e"),
        Ok("/a b\\c\n#d/#e".into())
    );
    assert_eq!(plain(""), Ok(String::new()));
}

#[test]
fn only_literal_text_is_fixed() {
    let table = [
        ("", Some("")),
        ("/srv/a##b", Some("/srv/a#b")),
        ("src", Some("src")),
        ("/srv/#S", None),
        ("#{@dir}", None),
        ("#{?pane_active,a,b}", None),
    ];
    for (text, fixed) in table {
        let format = Format::parse(text, Scope::Pane, "x").unwrap();
        assert_eq!(format.fixed_text(), fixed, "{text:?}");
    }
}
