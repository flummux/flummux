//! Tests of what the status bar adds to the format engine: the `=N:` and
//! `pN:` modifiers of every format, and the status formats.

use super::tests::{Hosted, hosted, sample, thrice};
use super::*;
use crate::command::PaneRow;

/// The expansion of `text`, parsed as a listing's format for panes, against
/// [`sample`] and `user`, or the text of the error it gives.
fn listed(text: &str, user: &UserOptions) -> Result<String, String> {
    let format =
        Format::parse(text, Scope::Pane, "list-panes").map_err(|error| error.to_string())?;
    let mut out = String::new();
    let row = sample();
    format
        .expand_text(
            &Context {
                row: &row,
                user: UserValues::new(user, None),
            },
            &mut out,
            &mut Budget::new(MAX_STEPS),
        )
        .map_err(|error| error.to_string())?;
    Ok(out)
}

/// [`listed`] with no user options.
fn plain(text: &str) -> Result<String, String> {
    listed(text, &UserOptions::default())
}

#[test]
fn a_value_is_cut_to_its_first_or_last_cells() {
    assert_eq!(plain("#{=2:session_name}"), Ok("wo".into()));
    assert_eq!(plain("#{=-2:session_name}"), Ok("rk".into()));
}

#[test]
fn a_value_is_padded_right_or_left() {
    assert_eq!(plain("#{p6:window_name}|"), Ok("vim   |".into()));
    assert_eq!(plain("#{p-6:window_name}"), Ok("   vim".into()));
}

#[test]
fn a_user_option_can_be_cut() {
    let table = [("u".to_owned(), "xyz".to_owned())].into_iter().collect();
    let user = UserOptions::resolve(&table).unwrap();
    assert_eq!(listed("#{=1:@u}", &user), Ok("x".into()));
}

#[test]
fn a_width_is_one_to_65535() {
    for text in ["#{=0:session_name}", "#{=65536:session_name}"] {
        assert_eq!(
            plain(text),
            Err(format!("a width is 1 to 65535: {text}")),
            "{text}"
        );
    }
}

#[test]
fn other_modifier_forms_are_not_supported() {
    for text in [
        "#{=/5/...:session_name}",
        "#{=5;p5:session_name}",
        "#{=5:#S}",
    ] {
        assert_eq!(
            plain(text),
            Err(format!("not supported in a format: {text}")),
            "{text}"
        );
    }
}

#[test]
fn a_variable_starting_with_p_is_still_a_variable() {
    assert_eq!(plain("#{pane_id}"), Ok("%5".into()));
}

#[test]
fn a_modifier_uses_its_variable() {
    let format = Format::parse("#{=3:pane_current_command}", Scope::Pane, "x").unwrap();
    assert!(format.uses(Variable::PaneCurrentCommand));
}

/// [`sample`], with a reading of the local time.
struct Timed(PaneRow);

impl Fields for Timed {
    fn value(&self, var: Variable) -> Option<Value<'_>> {
        self.0.value(var)
    }

    fn local_time(&self) -> Option<&LocalTime> {
        Some(&TIME)
    }
}

static TIME: std::sync::LazyLock<LocalTime> = std::sync::LazyLock::new(sample_time);

/// The expansion of the status format `text` against `row`, or the text of
/// the error it gives.
fn status_in(text: &str, row: &dyn Fields) -> Result<String, String> {
    let format = Format::parse_status(text, "status-right").map_err(|error| error.to_string())?;
    let mut out = String::new();
    let user = UserOptions::default();
    format
        .expand_text(
            &Context {
                row,
                user: UserValues::new(&user, None),
            },
            &mut out,
            &mut Budget::new(MAX_STEPS),
        )
        .map_err(|error| error.to_string())?;
    Ok(out)
}

/// [`status_in`] against [`sample`] with [`sample_time`].
fn status(text: &str) -> Result<String, String> {
    status_in(text, &Timed(sample()))
}

#[test]
fn a_status_format_converts_the_time() {
    assert_eq!(status("%H:%M %d-%b-%y"), Ok("14:05 09-Dec-26".into()));
    assert_eq!(status("#{?pane_active,%H,x}"), Ok("14".into()));
}

#[test]
fn a_double_percent_is_one_percent() {
    assert_eq!(status("100%%"), Ok("100%".into()));
}

#[test]
fn a_bad_conversion_is_named() {
    assert_eq!(
        status("%Q"),
        Err("unknown time conversion %Q: write %% for a %".into())
    );
    assert_eq!(
        status("ab%"),
        Err("format ends with a lone %; write %% for a %".into())
    );
    assert_eq!(
        status("%#S"),
        Err("unknown time conversion %#: write %% for a %".into())
    );
}

#[test]
fn a_time_before_the_first_reading_is_empty() {
    assert_eq!(status_in("%H:%M", &sample()), Ok(":".into()));
}

#[test]
fn other_formats_keep_percent_as_text() {
    assert_eq!(plain("50% %H"), Ok("50% %H".into()));
}

#[test]
fn a_time_uses_no_variable() {
    let format = Format::parse_status("%H", "status-right").unwrap();
    assert!(!Variable::ALL.iter().any(|&variable| format.uses(variable)));
}

/// [`sample`], with the outputs of two `#()` commands.
struct Jobbed(PaneRow);

impl Fields for Jobbed {
    fn value(&self, var: Variable) -> Option<Value<'_>> {
        self.0.value(var)
    }

    fn job_output(&self, command: &str) -> Option<&str> {
        match command {
            "uptime" => Some("up 3 days"),
            "styled" => Some("#[fg=red]x"),
            _ => None,
        }
    }
}

/// [`status_in`] against [`Jobbed`].
fn jobbed(text: &str) -> Result<String, String> {
    status_in(text, &Jobbed(sample()))
}

/// The `#()` commands of the status format `text`.
fn commands(text: &str) -> Vec<String> {
    let format = Format::parse_status(text, "status-right").unwrap();
    format.commands().into_iter().map(str::to_owned).collect()
}

#[test]
fn a_command_inserts_its_output() {
    assert_eq!(jobbed("[#(uptime)]"), Ok("[up 3 days]".into()));
    assert_eq!(jobbed("[#(never)]"), Ok("[]".into()));
}

#[test]
fn a_command_ends_at_its_matching_parenthesis() {
    assert_eq!(commands("#(echo (a))x"), ["echo (a)"]);
    assert_eq!(commands("#(a)#{?pane_active,#(b),}#(a)"), ["a", "b", "a"]);
    assert_eq!(
        commands("#{?pane_active,#(printf a,b),#(awk '{print}')}"),
        ["printf a,b", "awk '{print}'"]
    );
    assert_eq!(jobbed("#(echo (a)"), Err("unclosed #( in format".into()));
    assert_eq!(plain("#(date"), Err("not supported in a format: #(".into()));
}

#[test]
fn a_command_is_run_as_written() {
    assert_eq!(
        jobbed("#(echo #{pane_id})"),
        Err("a #(command) is run as written and cannot hold a #: #(echo #{pane_id})".into())
    );
    assert_eq!(jobbed("#()"), Err("a #() needs a command".into()));
    assert_eq!(commands("#(date +%s)"), ["date +%s"]);
}

#[test]
fn an_output_is_text() {
    assert_eq!(jobbed("#(styled)"), Ok("#[fg=red]x".into()));
    let refused = Err("#(…) output is text, which a style cannot hold: #(uptime)".into());
    assert_eq!(jobbed("#[fg=#(uptime)]"), refused);
    assert_eq!(jobbed("#[#{?pane_active,fg=#(uptime),}]"), refused);
    assert_eq!(commands("#[fg=red]#(uptime)"), ["uptime"]);
}

#[test]
fn a_command_is_only_in_a_status_format() {
    assert_eq!(
        plain("#(uptime)"),
        Err("not supported in a format: #(".into())
    );
}

#[test]
fn status_line_style_words_are_named_as_not_supported() {
    for word in [
        "align=right",
        "fill=red",
        "list=on",
        "range=left",
        "norange",
        "nolist",
        "push-default",
        "pop-default",
    ] {
        assert_eq!(
            jobbed(&format!("#[{word}]")),
            Err(format!("invalid style in format: {word} is not supported")),
            "{word}"
        );
    }
}

const BOX: &str = "box.example.org";

#[test]
fn the_host_name_is_in_every_format() {
    for text in ["#H", "#{host}"] {
        assert_eq!(hosted(text, Scope::Pane, BOX), Ok(BOX.into()), "{text}");
    }
    for text in ["#h", "#{host_short}"] {
        assert_eq!(hosted(text, Scope::Pane, BOX), Ok("box".into()), "{text}");
    }
    assert_eq!(
        hosted("#H #h", Scope::Session, BOX),
        Ok(format!("{BOX} box"))
    );
    let timed = Timed(sample());
    let row = Hosted {
        row: &timed,
        host: BOX,
    };
    assert_eq!(status_in("#H #h", &row), Ok(format!("{BOX} box")));
}

#[test]
fn a_host_name_can_be_tested_cut_and_escaped() {
    for (host, held) in [("box", "yes"), ("", "no"), ("0", "no")] {
        assert_eq!(
            hosted("#{?host,yes,no}", Scope::Pane, host),
            Ok(held.into()),
            "{host:?}"
        );
    }
    let wide = "世界.example";
    assert_eq!(hosted("#{=1:host}", Scope::Pane, wide), Ok(String::new()));
    assert_eq!(hosted("#{=2:host}", Scope::Pane, wide), Ok("世".into()));
    assert_eq!(hosted("#h", Scope::Pane, wide), Ok("世界".into()));
    let odd = "a\\b\u{7}.x";
    assert_eq!(hosted("#H", Scope::Pane, odd), Ok("a\\134b\\007.x".into()));
    assert_eq!(hosted("#h", Scope::Pane, odd), Ok("a\\134b\\007".into()));
}

#[test]
fn a_row_that_names_no_host_gives_the_server_s() {
    assert_eq!(sample().host_name(), crate::host::host_name());
}

#[test]
fn naming_the_host_uses_no_row_variable() {
    let format = Format::parse("#H #h", Scope::Pane, "x").unwrap();
    assert!(
        Variable::ALL
            .into_iter()
            .filter(|variable| variable.scope() != Scope::Session)
            .all(|variable| !format.uses(variable))
    );
}

#[test]
fn expansions_that_share_bytes_are_bounded_together() {
    let padded = "#{p40000:@unset}";
    let user = UserOptions::default();
    let mut shared = Budget::new(MAX_STEPS).with_bytes(100_000);
    let (out, results) = thrice(padded, &user, &mut shared);
    assert_eq!(results, [Ok(()), Ok(()), Err(ExpandError::BytesSpent)]);
    assert_eq!(out.len(), 80_000);
    let (_, alone) = thrice(padded, &user, &mut Budget::new(MAX_STEPS));
    assert_eq!(alone, [Ok(()), Ok(()), Ok(())]);
}

#[test]
fn bytes_a_failed_expansion_wrote_leave_nothing_to_spend() {
    let user = UserOptions::default();
    let mut shared = Budget::new(MAX_STEPS).with_bytes(100_000);
    let (_, results) = thrice("#{p40000:@unset}", &user, &mut shared);
    assert_eq!(results[2], Err(ExpandError::BytesSpent));
    let (out, after) = thrice("#S", &user, &mut shared);
    assert_eq!(after, [const { Err(ExpandError::BytesSpent) }; 3]);
    assert_eq!(out, "");
}

#[test]
fn an_expansion_over_its_own_bytes_is_too_large_while_shared_bytes_remain() {
    let format = Format::parse("#{p40000:@unset}#{p40000:@unset}", Scope::Pane, "x").unwrap();
    let (row, user) = (sample(), UserOptions::default());
    let mut budget = Budget::new(MAX_STEPS).with_bytes(MAX_EXPANDED_BYTES + 1);
    assert_eq!(
        format.expand_text(
            &Context {
                row: &row,
                user: UserValues::new(&user, None)
            },
            &mut String::new(),
            &mut budget
        ),
        Err(ExpandError::TooLarge)
    );
}
