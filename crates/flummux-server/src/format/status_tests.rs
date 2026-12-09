//! Tests of what the status bar adds to the format engine: the `=N:` and
//! `pN:` modifiers of every format, and the status formats.

use super::tests::sample;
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
            &Context { row: &row, user },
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
            &Context { row, user: &user },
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
