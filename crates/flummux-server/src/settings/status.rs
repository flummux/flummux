//! The status bar's options, resolved and checked.

use std::time::Duration;

use flummux_config::{Options, Status, StatusPosition};
use flummux_protocol::Style;

use crate::command::PaneFields;
use crate::format::{Format, Reading, UserOptions, Variable};
use crate::render::parse_style;
use crate::settings::{SettingsError, at_most, option_place};

/// The most different `#(command)`s the status formats may hold together.
pub(crate) const MAX_STATUS_COMMANDS: usize = 16;

/// The longest `status-interval`, in seconds: a day.
const MAX_STATUS_INTERVAL: u32 = 86_400;

/// The longest `status-left-length` and `status-right-length`, in cells.
const MAX_STATUS_LENGTH: u16 = 32_767;

/// How the status bar looks and what it shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StatusOptions {
    /// The row the bar takes; `None` when the bar is off.
    pub(crate) position: Option<StatusPosition>,
    /// Time between ticks; `None` ticks once only.
    pub(crate) interval: Option<Duration>,
    /// The style every part starts in, and of the cells the parts leave.
    pub(crate) style: Style,
    /// `status-left`.
    pub(crate) left: Format,
    /// The most cells `status-left` takes.
    pub(crate) left_length: u16,
    /// `status-right`.
    pub(crate) right: Format,
    /// The most cells `status-right` takes.
    pub(crate) right_length: u16,
    /// `window-status-format`, for every window but the current one.
    pub(crate) window: Format,
    /// `window-status-current-format`, for the current window.
    pub(crate) current: Format,
    /// `window-status-separator`, between two entries of the window list.
    pub(crate) separator: Format,
    /// Every different `#(command)` of the five formats, in the order they
    /// first appear.
    pub(crate) commands: Vec<String>,
    /// The costly pane fields the five formats show: the command when one of
    /// them may, an `E:` counting as showing it, but directories only when one
    /// reaches `pane_current_path` ([`Format::reaches`]), since on macOS
    /// reading one can wait for a network mount and the bar is drawn without
    /// anybody asking for it.
    pub(crate) fields: PaneFields,
    /// Whether `window-status-format` reaches `pane_title`
    /// ([`Format::reaches`]), so that the bar shows the titles of windows
    /// other than the current one.
    pub(crate) window_titles: bool,
    /// Whether one of the five formats reaches one of
    /// [`Variable::OF_AN_AGENT`] ([`Format::reaches`]), so that the bar
    /// follows the states of agents.
    pub(crate) agents: bool,
}

impl StatusOptions {
    /// Resolves and checks the status options of `options`, following the
    /// `E:` of its formats into the user options `user`. The environment
    /// variables its formats name are those of `reading`, which gathers a
    /// warning for each that is not set.
    ///
    /// # Errors
    ///
    /// [`SettingsError`] naming the first status option that is invalid.
    pub(crate) fn resolve(
        options: &Options,
        user: &UserOptions,
        reading: &mut Reading,
    ) -> Result<StatusOptions, SettingsError> {
        at_most(
            "status-interval",
            options.status_interval,
            MAX_STATUS_INTERVAL,
        )?;
        let style = parse_style(&options.status_style)
            .map_err(|message| SettingsError::option("status-style", message))?;
        let mut commands = Vec::new();
        let mut parse = |text: &str, name: &'static str| {
            let format = Format::parse_status(text, name, reading.environment())
                .map_err(|e| SettingsError::option(name, e.to_string()))?;
            reading.note_unset(&option_place(name), text);
            collect_commands(&format, name, &mut commands)?;
            Ok::<Format, SettingsError>(format)
        };
        let left = parse(&options.status_left, "status-left")?;
        let right = parse(&options.status_right, "status-right")?;
        let window = parse(&options.window_status_format, "window-status-format")?;
        let current = parse(
            &options.window_status_current_format,
            "window-status-current-format",
        )?;
        let separator = parse(&options.window_status_separator, "window-status-separator")?;
        let formats = [&left, &right, &window, &current, &separator];
        let fields = PaneFields {
            current_command: formats.iter().any(|f| f.uses(Variable::PaneCurrentCommand)),
            current_path: formats
                .iter()
                .any(|f| f.reaches(Variable::PaneCurrentPath, user)),
        };
        let window_titles = window.reaches(Variable::PaneTitle, user);
        let agents = Variable::OF_AN_AGENT
            .iter()
            .any(|&variable| formats.iter().any(|f| f.reaches(variable, user)));
        Ok(StatusOptions {
            position: (options.status == Status::On).then_some(options.status_position),
            interval: (options.status_interval > 0)
                .then(|| Duration::from_secs(u64::from(options.status_interval))),
            style,
            left,
            left_length: length(options.status_left_length, "status-left-length")?,
            right,
            right_length: length(options.status_right_length, "status-right-length")?,
            window,
            current,
            separator,
            commands,
            fields,
            window_titles,
            agents,
        })
    }
}

/// Adds each `#(command)` of `format` that `commands` does not hold yet.
///
/// # Errors
///
/// [`SettingsError`] at `name` when that makes more than
/// [`MAX_STATUS_COMMANDS`].
fn collect_commands(
    format: &Format,
    name: &str,
    commands: &mut Vec<String>,
) -> Result<(), SettingsError> {
    for command in format.commands() {
        if commands.iter().any(|known| known == command) {
            continue;
        }
        if commands.len() == MAX_STATUS_COMMANDS {
            return Err(SettingsError::option(
                name,
                format!("at most {MAX_STATUS_COMMANDS} #() commands in the status formats"),
            ));
        }
        commands.push(command.to_owned());
    }
    Ok(())
}

/// The cells a `*-length` option allows.
///
/// # Errors
///
/// [`SettingsError`] at `name` when `value` is over [`MAX_STATUS_LENGTH`].
fn length(value: u32, name: &str) -> Result<u16, SettingsError> {
    u16::try_from(value)
        .ok()
        .filter(|cells| *cells <= MAX_STATUS_LENGTH)
        .ok_or_else(|| SettingsError::option(name, format!("cannot exceed {MAX_STATUS_LENGTH}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::tests::user_options;

    /// Each of the five formats of the bar.
    const FORMATS: [fn(&mut Options) -> &mut String; 5] = [
        |o| &mut o.status_left,
        |o| &mut o.status_right,
        |o| &mut o.window_status_format,
        |o| &mut o.window_status_current_format,
        |o| &mut o.window_status_separator,
    ];

    fn resolve_with(edit: impl FnOnce(&mut Options)) -> Result<StatusOptions, SettingsError> {
        let mut options = Options::default();
        edit(&mut options);
        StatusOptions::resolve(&options, &UserOptions::default(), &mut Reading::default())
    }

    /// The options with `text` as the one `format` picks, under `user`.
    fn with_format(
        format: fn(&mut Options) -> &mut String,
        text: &str,
        user: &UserOptions,
    ) -> StatusOptions {
        let mut options = Options::default();
        text.clone_into(format(&mut options));
        StatusOptions::resolve(&options, user, &mut Reading::default()).unwrap()
    }

    fn error_with(edit: impl FnOnce(&mut Options)) -> String {
        resolve_with(edit).unwrap_err().to_string()
    }

    #[test]
    fn defaults_resolve_to_a_bar_at_the_bottom() {
        let status = resolve_with(|_| {}).unwrap();
        assert_eq!(status.position, Some(StatusPosition::Bottom));
        assert_eq!(status.interval, Some(Duration::from_secs(15)));
        assert_eq!(status.style, parse_style("bg=green,fg=black").unwrap());
        assert_eq!(status.commands, [] as [String; 0]);
    }

    #[test]
    fn off_has_no_position() {
        let status = resolve_with(|o| o.status = Status::Off).unwrap();
        assert_eq!(status.position, None);
    }

    #[test]
    fn interval_zero_has_no_timer() {
        let status = resolve_with(|o| o.status_interval = 0).unwrap();
        assert_eq!(status.interval, None);
    }

    #[test]
    fn each_bound_names_its_option() {
        assert!(resolve_with(|o| o.status_interval = 86_400).is_ok());
        assert_eq!(
            error_with(|o| o.status_interval = 86_401),
            "[options] status-interval: cannot exceed 86400"
        );
        assert!(resolve_with(|o| o.status_left_length = 32_767).is_ok());
        assert_eq!(
            error_with(|o| o.status_left_length = 32_768),
            "[options] status-left-length: cannot exceed 32767"
        );
        assert_eq!(
            error_with(|o| o.status_right_length = 32_768),
            "[options] status-right-length: cannot exceed 32767"
        );
    }

    #[test]
    fn a_bad_format_names_its_option() {
        assert_eq!(
            error_with(|o| o.status_left = "#{nope}".into()),
            "[options] status-left: unknown format variable: nope"
        );
        assert_eq!(
            error_with(|o| o.window_status_separator = "%Q".into()),
            "[options] window-status-separator: unknown time conversion %Q: write %% for a %"
        );
    }

    #[test]
    fn a_pattern_that_does_not_compile_names_its_option() {
        assert_eq!(
            error_with(|o| o.status_right = "#{s/(/b/:pane_current_path}".into()),
            "[options] status-right: invalid pattern in format: (: \
             found open group without closing ')'"
        );
    }

    #[test]
    fn a_command_in_a_style_is_refused_and_never_run() {
        assert_eq!(
            error_with(|o| o.status_right = "#[fg=#(pick-colour)]x".into()),
            "[options] status-right: #(…) output is text, which a style cannot hold: \
             #(pick-colour)"
        );
    }

    #[test]
    fn a_bad_style_names_its_option() {
        let error = error_with(|o| o.status_style = "fg=grene".into());
        assert!(error.starts_with("[options] status-style: "), "{error}");
    }

    #[test]
    fn commands_are_collected_once() {
        let status = resolve_with(|o| {
            o.status_left = "#(a)#(b)".into();
            o.status_right = "#(a)".into();
        })
        .unwrap();
        assert_eq!(status.commands, ["a", "b"]);
    }

    #[test]
    fn seventeen_commands_are_refused() {
        let sixteen = (0..16).fold(String::new(), |text, n| text + &format!("#(c{n})"));
        assert!(resolve_with(|o| o.status_right.clone_from(&sixteen)).is_ok());
        assert_eq!(
            error_with(|o| o.status_right = format!("{sixteen}#(c16)")),
            "[options] status-right: at most 16 #() commands in the status formats"
        );
    }

    #[test]
    fn fields_follow_the_formats() {
        let status = resolve_with(|o| {
            o.window_status_format = "#{pane_current_command}".into();
            o.status_right = "#{pane_current_path}".into();
        })
        .unwrap();
        assert_eq!(status.fields, PaneFields::ALL);
        assert_eq!(resolve_with(|_| {}).unwrap().fields, PaneFields::NONE);
    }

    #[test]
    fn a_directory_is_read_only_for_a_bar_that_reaches_it() {
        let user = user_options(&[
            ("clock", "#S"),
            ("path", "#{=-30:pane_current_path}"),
            ("via", "#{E:@path}"),
        ]);
        for (text, reads) in [
            ("#{pane_current_path}", true),
            ("#{?pane_active,#{pane_current_path},}", true),
            ("#{E:@via}", true),
            ("#{s/a/b/;=9:pane_current_path}", true),
            ("#{E:@clock}#{E:@unset}", false),
            ("#{@path}", false),
        ] {
            for format in FORMATS {
                let fields = with_format(format, text, &user).fields;
                assert_eq!(fields.current_path, reads, "{text}");
                assert_eq!(fields.current_command, text.contains("E:"), "{text}");
            }
        }
    }

    #[test]
    fn a_bar_shows_agents_if_any_format_reaches_a_variable_of_one() {
        let user = user_options(&[("who", "#{pane_agent}"), ("clock", "#S")]);
        for (text, shows) in [
            ("#{pane_agent}", true),
            ("#{pane_agent_state}", true),
            ("#{pane_agent_since}", true),
            ("#{window_agent_state}", true),
            ("#{?#{==:#{window_agent_state},waiting},x,}", true),
            ("#{E:@who}", true),
            ("#I:#W", false),
            ("#{@who}", false),
            ("#{E:@clock}", false),
        ] {
            for format in FORMATS {
                assert_eq!(with_format(format, text, &user).agents, shows, "{text}");
            }
        }
        assert!(!resolve_with(|_| {}).unwrap().agents);
    }

    #[test]
    fn window_titles_follow_the_format_of_the_other_windows() {
        let user = user_options(&[("title", "#T"), ("clock", "#S")]);
        for (text, shows) in [
            ("#{pane_title}", true),
            ("#{?pane_title,x,}", true),
            ("#{=21:pane_title}", true),
            ("#{E:@title}", true),
            ("#I:#W", false),
            ("#{@title}#{E:@clock}", false),
        ] {
            let options = Options {
                window_status_format: text.into(),
                window_status_current_format: "#T".into(),
                ..Options::default()
            };
            let status = StatusOptions::resolve(&options, &user, &mut Reading::default()).unwrap();
            assert_eq!(status.window_titles, shows, "{text}");
        }
    }
}
