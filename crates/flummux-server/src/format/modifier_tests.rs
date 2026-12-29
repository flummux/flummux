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

/// The expansion of a parsed format against [`sample`] and `user`, or the
/// text of the error that parsing or expanding it gives.
fn shown_with(format: Result<Format, FormatError>, user: &UserOptions) -> Result<String, String> {
    let format = format.map_err(|error| error.to_string())?;
    expand_parsed(&format, &sample(), UserValues::new(user, None))
}

/// [`shown_with`] the user options of [`options`].
fn shown(format: Result<Format, FormatError>) -> Result<String, String> {
    shown_with(format, &options())
}

/// `text` parsed as a pane format of the configuration, with `home` as the
/// value of `HOME`.
fn config(text: &str, home: Option<&str>) -> Result<Format, FormatError> {
    let environment = home.map(|home| ("HOME", home)).into_iter().collect();
    Format::parse_in(text, Scope::Pane, "x", Some(&environment))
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
fn a_time_shows_how_long_ago_it_was() {
    let user = user_options(&[
        ("then", "1699999939"),
        ("later", "1700000005"),
        ("name", "abc"),
    ]);
    for (text, expected) in [
        ("#{t/r:@then}", "1m1s"),
        ("#{t/r:session_name}|", "|"),
        ("#{t/r:@later}|", "|"),
        ("#{t/r:@name}|", "|"),
        ("#{t/r:@unset}|", "|"),
        ("#{p-8;t/r:@then}|", "    1m1s|"),
        ("#{t/r;p-8:@then}|", "    1m1s|"),
        ("#{=2;t/r:@then}", "1m"),
        ("#{s/s/X/;t/r:@then}", "1m1X"),
    ] {
        assert_eq!(
            shown_with(listed(text), &user).as_deref(),
            Ok(expected),
            "{text}"
        );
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
        "#{t:@v}",
        "#{t/p:@v}",
        "#{t/r/:@v}",
        "#{t/rx:@v}",
        "#{t/r;t/p:@v}",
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
    assert_eq!(shown(config(dollar, None)), unsupported(dollar));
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
        now: 0,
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

#[test]
fn a_variable_matches_as_literal_text() {
    let path = r"#{s!^$HOME(/|$)!~\1!:@p}";
    for (home, text, searched, expected) in [
        ("/home/a.b", path, "/home/a.b/src", "~/src"),
        ("/home/a.b", path, "/home/axb/src", "/home/axb/src"),
        ("/h/a b+(c", r"#{s!^${HOME}(/|$)!~\1!:@p}", "/h/a b+(c", "~"),
        ("a b", "#{s/(?x) $HOME $/X/:@p}", "a b", "X"),
        ("ab", "#{s/^$HOME*$/X/:@p}", "ababab", "X"),
        (r"\1", "#{s/(a)/$HOME/:@p}", "a", r"\1341"),
        ("x", "#{s/a$$/X/:@p}", "aa", "aX"),
        ("", "#{s/$HOME/X/:@p}", "ab", "ab"),
    ] {
        let user = user_options(&[("p", searched)]);
        let shown = shown_with(config(text, Some(home)), &user);
        assert_eq!(shown.as_deref(), Ok(expected), "{text} in {searched}");
    }
    let user = user_options(&[("p", "/home/a.b/src")]);
    assert_eq!(
        shown_with(listed(path), &user),
        Ok("/home/a.b/src".into()),
        "not from the configuration"
    );
}

#[test]
fn a_variable_that_cannot_be_literal_is_refused() {
    let of_pattern = |pattern: &str| format!("#{{s/{pattern}/x/:@v}}");
    for home in [Some("ab"), Some("("), None] {
        let error = |text: &str| config(text, home).unwrap_err().to_string();
        let reference = |written: &str| {
            format!(
                r"in an s, an environment variable cannot follow a \ or stand in [...]: {written}"
            )
        };
        for pattern in [
            r"\$HOME",
            "[$HOME]",
            "[^a$HOME]",
            "[[#:alpha#:]$HOME]",
            r"a\$HOME(b)",
            r"\$HOME\$HOME",
        ] {
            assert_eq!(
                error(&of_pattern(pattern)),
                reference(pattern),
                "{pattern} with {home:?}"
            );
        }
        assert_eq!(error(r"#{s/a/\$HOME/:@v}"), reference(r"\$HOME"));
        for pattern in [r"\\$HOME", "[a]$HOME", "($HOME)"] {
            assert!(
                config(&of_pattern(pattern), home).is_ok(),
                "{pattern} with {home:?}"
            );
        }
        assert_eq!(
            error(&of_pattern(r"(\$HOME")),
            r"invalid pattern in format: (\$HOME: found open group without closing ')'"
        );
        let flags = error(&of_pattern("(?i${HOME}s)a"));
        assert!(
            flags.starts_with("invalid pattern in format: (?i${HOME}s)a: "),
            "{flags}"
        );
    }
}

#[test]
fn a_variable_too_large_for_a_pattern_fails_the_expansion() {
    let long = "v".repeat(100_000);
    let format = || config("#{s/$HOME/x/:@p}", Some(&long));
    let error = "the pattern of an s is too large with its environment variables";
    assert_eq!(
        shown_with(format(), &user_options(&[("p", "v")])),
        Err(error.into())
    );
    assert_eq!(
        shown_with(format(), &user_options(&[("p", "")])),
        Ok(String::new())
    );
}
