//! Tests of how formats expand references to environment variables.

use super::status_tests::Timed;
use super::tests::{expand_parsed, expand_plainly, sample};
use super::*;

/// The expansion of a parsed format against [`sample`] with a reading of
/// the time and no user options, or the text of the error that parsing or
/// expanding it gives.
fn shown(format: Result<Format, FormatError>) -> Result<String, String> {
    let format = format.map_err(|error| error.to_string())?;
    let user = UserOptions::default();
    expand_parsed(&format, &Timed(sample()), UserValues::new(&user, None))
}

/// The variables the configuration's formats read here.
fn environment() -> Environment {
    [
        ("NAME", "val"),
        ("EMPTY", ""),
        ("COLOUR", "#1e1e2e"),
        ("ODD", "#S,}%H$NAME"),
    ]
    .into_iter()
    .collect()
}

/// The expansion of `text`, a format of the configuration read in
/// `environment`.
fn config_in(text: &str, environment: &Environment) -> Result<String, String> {
    shown(Format::parse_in(text, Scope::Pane, "x", Some(environment)))
}

/// [`config_in`] with [`environment`].
fn config(text: &str) -> Result<String, String> {
    config_in(text, &environment())
}

/// The expansion of `text`, a status format of the configuration read in
/// [`environment`].
fn status(text: &str) -> Result<String, String> {
    shown(Format::parse_status(text, "status-right", &environment()))
}

/// The expansion of `text`, which is not from the configuration.
fn plain(text: &str) -> Result<String, String> {
    shown(Format::parse(text, Scope::Pane, "x"))
}

#[test]
fn references_become_values_in_the_formats_own_text() {
    for (text, expected) in [
        ("[$NAME]", "[val]"),
        ("${NAME}x $NAMEx", "valx "),
        ("$EMPTY$NOPE.", "."),
        ("$$NAME $$$NAME $$", "$NAME $val $"),
        ("end$ (/|$) $5 $#S", "end$ (/|$) $5 $work"),
        ("#{?pane_active,${NAME},no}", "val"),
        ("#{?pane_active,$${,no}", "${"),
        ("#{==:val,$NAME}#{!=:$NOPE,}", "10"),
        ("#{?#{!=:$NAME,},set,unset}", "set"),
        ("#{?#{&&:$NAME,$EMPTY},a,b}", "b"),
        ("##$NAME", "#val"),
    ] {
        assert_eq!(config(text), Ok(expected.into()), "{text}");
        assert_eq!(status(text), Ok(expected.into()), "{text}");
    }
}

#[test]
fn a_value_is_text() {
    for text in [
        "$ODD",
        "#{?pane_active,$ODD,no}",
        "#{?pane_active,${ODD},no}",
    ] {
        assert_eq!(config(text), Ok("#S,}%H$NAME".into()), "{text}");
        assert_eq!(status(text), Ok("#S,}%H$NAME".into()), "{text}");
    }
}

#[test]
fn a_value_is_escaped_as_values_are_and_compared_raw() {
    let environment = [("V", "a\u{1b}\\")].into_iter().collect();
    assert_eq!(config_in("$V", &environment), Ok("a\\033\\134".into()));
    assert_eq!(
        config_in("#{==:$V,a\u{1b}\\}", &environment),
        Ok("1".into())
    );
}

#[test]
fn a_value_in_a_style_is_read_as_style_words_when_expanded() {
    assert_eq!(
        config("#[fg=$COLOUR,bold]x"),
        Ok("#[fg=##1e1e2e,bold]x".into())
    );
    let error = config("#[fg=$NOPE]x").unwrap_err();
    assert!(error.starts_with("invalid style #[fg=]: "), "{error}");
    assert!(Format::parse_in("#[fg=$NOPE]x", Scope::Pane, "x", Some(&environment())).is_ok());
}

#[test]
fn a_command_is_left_to_its_shell() {
    let text = "$NAME#{?pane_active,#(echo $NAME ${A:-b} $1 $$),}";
    let format = Format::parse_status(text, "status-right", &environment()).unwrap();
    assert_eq!(format.commands(), ["echo $NAME ${A:-b} $1 $$"]);
}

#[test]
fn names_are_not_text() {
    for (text, error) in [
        ("#{$NAME}", "not supported in a format: #{$NAME}"),
        ("#{?$NAME,a,b}", "unknown format variable: $NAME"),
        ("#{?${NAME},a,b}", "unknown format variable: ${NAME}"),
        ("#$NAME", "unknown format sequence #$: write ## for a #"),
    ] {
        assert_eq!(config(text), Err(error.into()), "{text}");
    }
    assert_eq!(
        status("%$NAME"),
        Err("unknown time conversion %$: write %% for a %".into())
    );
    assert_eq!(status("$NAME%H"), status("val%H"));
}

#[test]
fn a_format_that_is_not_from_the_config_keeps_every_dollar() {
    for text in ["$NAME ${NAME} $$ $NOPE", "${NAME:-x} ${}"] {
        assert_eq!(plain(text), Ok(text.into()));
    }
    assert_eq!(plain("#{?pane_active,${NAME},x}"), Ok("${NAME,x}".into()));
}

#[test]
fn a_user_option_expanded_as_a_format_holds_its_values_as_text() {
    let table = [("x".to_owned(), "$V$$V #S".to_owned())]
        .into_iter()
        .collect();
    let environment = [("V", "#S")].into_iter().collect();
    let user = UserOptions::resolve(&table, &mut Reading::new(&environment)).unwrap();
    let format = Format::parse("#{@x}|#{E:@x}", Scope::Pane, "x").unwrap();
    let shown = expand_parsed(&format, &sample(), UserValues::new(&user, None));
    assert_eq!(shown, Ok("#S$V #S|#S$V work".into()));
}

#[test]
fn a_sessions_own_value_is_never_expanded() {
    let table = [("x".to_owned(), "$NAME".to_owned())].into_iter().collect();
    let config = UserOptions::resolve(&table, &mut Reading::new(&environment())).unwrap();
    let format = Format::parse("#{@x}|#{E:@x}", Scope::Pane, "x").unwrap();
    for (own, expected) in [(Some(&table), "$NAME|$NAME"), (None, "val|val")] {
        let shown = expand_parsed(&format, &sample(), UserValues::new(&config, own));
        assert_eq!(shown, Ok(expected.into()));
    }
}

#[test]
fn a_reference_is_not_fixed_text_and_expands_plainly_to_its_value() {
    let environment: Environment = [("NAME", "a\\b c")].into_iter().collect();
    let parse = |text| Format::parse_in(text, Scope::Pane, "x", Some(&environment)).unwrap();
    let format = parse("/srv/$NAME");
    assert_eq!(format.fixed_text(), None);
    assert_eq!(expand_plainly(&format, &sample()), Ok("/srv/a\\b c".into()));
    assert_eq!(parse("/srv/$$NAME").fixed_text(), Some("/srv/$NAME"));
}
