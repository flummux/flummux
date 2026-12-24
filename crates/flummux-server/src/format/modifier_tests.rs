//! Tests of the `s` modifier and of chains of modifiers in whole formats.

use super::tests::{expand_parsed, sample, user_options};
use super::*;

/// The user options the formats here read.
fn options() -> UserOptions {
    user_options(&[
        ("v", "abABab"),
        ("x", "foobar"),
        ("c", "a,b}c"),
        ("k", "a:b;c"),
        ("p", "/Users/me/src"),
        ("colour", "xred"),
        ("t", "#{s/w/W/:session_name}"),
        ("bad", "#{s/(/x/:session_name}"),
    ])
}

/// The expansion of a parsed format against [`sample`] and [`options`], or
/// the text of the error that parsing or expanding it gives.
fn shown(format: Result<Format, FormatError>) -> Result<String, String> {
    let format = format.map_err(|error| error.to_string())?;
    expand_parsed(&format, &sample(), UserValues::new(&options(), None))
}

/// `text` parsed as a pane format that is not from the configuration.
fn listed(text: &str) -> Result<Format, FormatError> {
    Format::parse(text, Scope::Pane, "x")
}

/// `text` parsed as a status format in an environment that holds nothing.
fn status(text: &str) -> Result<Format, FormatError> {
    Format::parse_status(text, "status-right", &Environment::default())
}

/// The expansion of the pane format `text`, or the text of its error.
fn expand(text: &str) -> Result<String, String> {
    shown(listed(text))
}

/// The error of a `text` that holds a sequence tmux may know and this
/// engine does not.
fn unsupported(text: &str) -> Result<String, String> {
    Err(format!("not supported in a format: {text}"))
}

/// The error of an `s` whose pattern or replacement `text` is not fixed.
fn not_fixed(text: &str) -> Result<String, String> {
    Err(format!(
        "an s takes fixed text only, with ## for a # and, in a status format, %% for a %: {text}"
    ))
}

#[test]
fn a_format_replaces_text() {
    for (text, expected) in [
        (r"#{s/a(.)/\1x/i:@v}", "bxBxbx"),
        (r"#{s!^/Users/me(/|$)!~\1!:@p}", "~/src"),
        ("#{s,a,b,:@v}", "bbABbb"),
        ("#{s{a{b{:@v}", "bbABbb"),
        ("#{s_a_b_:@v}", "bbABbb"),
        ("#{s/a/b:@v}", "bbABbb"),
        ("#{s@a@b:@v}", "bbABbb"),
        ("#{s/a/b//:@v}", "bbABbb"),
        ("#{s$a$b$:@v}", "bbABbb"),
        ("#{s%a%b%:@v}", "bbABbb"),
        ("#{s_o_b:session_name}", "wbrk"),
        ("#{s/a/b/i/:@v}", "bbbBbb"),
        ("#{s/a//:@v}", "bABb"),
        ("#{s/[[:alpha:]]/x/:@v}", "xxxxxx"),
        ("#{s/[[#:alpha#:]]/x/:@v}", "xxxxxx"),
        ("#{s/o{2#}/0/:@x}", "f0bar"),
        ("#{?pane_active,#{s/,/-/:@c},no}", "a-b}c"),
        ("#{?pane_active,#{s/#,/-/:@c},no}", "a-b}c"),
        ("#{s/#}/-/:@c}", "a,b-c"),
        ("#{s/:/-/:@k}", "a-b;c"),
        ("#{s/#:/-/:@k}", "a-b;c"),
        ("#{s/;/##/:@k}", "a:b#c"),
        ("#{s/a/b#:c:@v}", "b:cbABb:cb"),
        ("#{s/a/b#:c/:@v}", "b:cbABb:cb"),
        ("#{s/a/b##:@v}", "b#bABb#b"),
        ("#{s/1/one/:session_attached}", "one"),
        ("#{s/a/b/:@unset}|", "|"),
        (r"#{s/k/\\/:session_name}", r"wor\134"),
        ("#{s/t/#}/:pane_title}", r"}\033"),
        ("#{E:@t}", "Work"),
    ] {
        assert_eq!(expand(text).as_deref(), Ok(expected), "{text}");
    }
}

#[test]
fn modifiers_run_in_tmuxs_order() {
    for (text, expected) in [
        ("#{=3;s/a/xx/:@v}", "xxb"),
        ("#{s/a/xx/;=3:@v}", "xxb"),
        ("#{=-3;s/a/xx/:@v}", "xxb"),
        ("#{p10;s/a/xx/:@v}|", "xxbABxxb  |"),
        ("#{s/a/b/;s/b/c/:@v}", "ccABcc"),
        ("#{s/a/b;s/b/c/:@v}", "ccABcc"),
        ("#{s/a/b;s/b/c:@v}", "ccABcc"),
        ("#{s/a/b/i/;=3:@v}", "bbb"),
        ("#{;s/a/b/:@v}", "bbABbb"),
        ("#{s/a/b/;:@v}", "bbABbb"),
        ("#{=3;:@v}", "abA"),
        ("#{=3;=5:@v}", "abABa"),
        ("#{p10;=3:@v}|", "abA       |"),
        ("#{=2;=4;p6;p-8;s/a/x/:@v}|", "    xbAB|"),
    ] {
        assert_eq!(expand(text).as_deref(), Ok(expected), "{text}");
    }
}

#[test]
fn what_is_not_supported_is_named() {
    for (text, named) in [
        ("#{s/#{session_name}/x/:@v}", "#{session_name}"),
        ("#{s/a/#S/:@v}", "#S"),
        ("#{s/#(a/b)/x/:@v}", "#(a/b)"),
        ("#{s/a#/x/:@v}", "a#"),
        ("#{s/a/b#;c/:@v}", "b#"),
    ] {
        assert_eq!(expand(text), not_fixed(named), "{text}");
    }
    for text in [
        "#{s/a/b/g:@v}",
        "#{s/a/b/ii:@v}",
        "#{s/a:@v}",
        "#{s/a/:@v}",
        "#{s/a/;=3:@v}",
        "#{s/a/b:c/:@v}",
        "#{s/a/b;c/:@v}",
        "#{s:@v}",
        "#{s-a-b-:@v}",
        "#{s/a/b/:#S}",
        "#{s/a/b/;E:@v}",
        "#{s/a/b/;;:@v}",
        "#{;:@v}",
        "#{s/a/b/}",
    ] {
        assert_eq!(expand(text), unsupported(text), "{text}");
    }
    let open = "found open group without closing ')'";
    for (text, error) in [
        (
            r"#{s|^/Users/me(/|$)|~\1|:@p}",
            format!("invalid pattern in format: ^/Users/me(/: {open}"),
        ),
        (
            r"#{s/(a)/\2/:@v}",
            r"the replacement names \2, a group the pattern does not have".into(),
        ),
        (
            "#{s/a/b/;=0:@v}",
            "a width is 1 to 65535: #{s/a/b/;=0:@v}".into(),
        ),
        (
            "#{E:@bad}",
            format!("user option @bad is not a format: invalid pattern in format: (: {open}"),
        ),
    ] {
        assert_eq!(expand(text), Err(error), "{text}");
    }
}

#[test]
fn a_status_format_writes_a_percent_twice() {
    let status = |text: &str| shown(status(text));
    assert_eq!(status("#{s/k/%%/:session_name}"), Ok("wor%".into()));
    assert_eq!(status("#{s/k/%H/:session_name}"), not_fixed("%H"));
    assert_eq!(
        status("#{s/k/%Q/:session_name}"),
        Err("unknown time conversion %Q: write %% for a %".into())
    );
    assert_eq!(
        status("#{s/50%/x/:@v}"),
        Err("unknown time conversion %/: write %% for a %".into())
    );
    assert_eq!(expand("#{s/k/%H/:session_name}"), Ok("wor%H".into()));
}

#[test]
fn a_character_the_format_reads_is_no_delimiter() {
    let dollar = "#{s$a$b$:@v}";
    let config = Format::parse_in(dollar, Scope::Pane, "x", Some(&Environment::default()));
    assert_eq!(shown(config), unsupported(dollar));
    for text in [dollar, "#{s%a%b%:@v}"] {
        assert_eq!(shown(status(text)), unsupported(text));
    }
}

#[test]
fn a_style_follows_the_value() {
    for (text, expected) in [
        ("#[fg=#{s/x//:@colour}]y", Ok("#[fg=red]y")),
        (
            "#[fg=colour#{s/1/2/:session_attached}]y",
            Ok("#[fg=colour2]y"),
        ),
        (
            "#[fg=#{s/t/red/:pane_title}]y",
            Err("#{pane_title} is text, which a style cannot hold"),
        ),
    ] {
        let expansion = expand(text);
        assert_eq!(
            expansion.as_deref().map_err(String::as_str),
            expected,
            "{text}"
        );
    }
}

#[test]
fn a_substitution_uses_its_variable() {
    let format = listed("#{=9;s/a/b/:pane_current_path}").unwrap();
    for (variable, named) in [
        (Variable::PaneCurrentPath, true),
        (Variable::PaneTitle, false),
    ] {
        assert_eq!(format.uses(variable), named);
        assert_eq!(format.reaches(variable, &options()), named);
    }
}

#[test]
fn a_substitution_takes_steps_from_the_budget() {
    let format = listed("#{s/k/x/:session_name}").unwrap();
    let (row, user) = (sample(), options());
    let ctx = Context {
        row: &row,
        user: UserValues::new(&user, None),
    };
    let mut out = String::new();
    let mut budget = Budget::new(10);
    assert_eq!(format.expand_text(&ctx, &mut out, &mut budget), Ok(()));
    assert_eq!((out.as_str(), budget), ("worx", Budget::new(0)));
    assert_eq!(
        format.expand_text(&ctx, &mut out, &mut Budget::new(9)),
        Err(ExpandError::BudgetSpent)
    );
}

#[test]
fn no_short_substitution_panics() {
    let characters = [
        "/", "#", "{", "}", "(", ")", "[", "\\", "1", "*", ";", ":", "%", "$", "é",
    ];
    let mut texts = vec![String::new()];
    let mut last = 0;
    for _ in 0..3 {
        let longest = last..texts.len();
        last = longest.end;
        for at in longest {
            for character in characters {
                texts.push(format!("{}{character}", texts[at]));
            }
        }
    }
    assert_eq!(texts.len(), 1 + 15 + 15 * 15 + 15 * 15 * 15);
    let mut expanded = 0;
    for text in &texts {
        for text in [format!("#{{s/{text}:@v}}"), format!("#{{s/{text}/x/:@v}}")] {
            for format in [listed(&text), status(&text)] {
                expanded += usize::from(shown(format).is_ok());
            }
        }
    }
    assert_ne!(expanded, 0);
}
