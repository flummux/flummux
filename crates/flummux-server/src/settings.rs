//! The configuration the server runs with, resolved from a `Config`.

use std::path::PathBuf;
use std::time::Duration;

use flummux_config::{
    BellAction, BoxPosition, Config, ConfigError, ConfigFile, ConfigSource, FileError,
    MessageOptions, MessageType, ModeKeys, PromptOptions, RemainOnExit, SetClipboard, VisualBell,
};
use flummux_protocol::Color;

use crate::bindings::KeyTable;
use crate::command::MessageOverrides;
use crate::format::{Format, Scope, UserOptions, Variable};
use crate::layout::MainPane;
use crate::policy::Policy;
use crate::render::{Look, MAX_RIPPLE_DEPTH, parse_colour};

mod size;

pub(crate) use size::Sizing;

mod status;

pub(crate) use status::{MAX_STATUS_COMMANDS, StatusOptions};

/// The shell used when neither `default-shell` nor `$SHELL` names one.
const FALLBACK_SHELL: &str = "/bin/sh";

/// The highest `base-index`, as in tmux, which keeps window indices from
/// overflowing; also the highest `pane-base-index`.
const MAX_BASE_INDEX: u32 = i32::MAX.unsigned_abs();
/// The highest `escape-time` in milliseconds, as in tmux.
const MAX_ESCAPE_TIME: u32 = 10_000;

/// The highest `history-limit`: a million lines of history per pane.
const MAX_HISTORY_LIMIT: u32 = 1_000_000;

/// The highest `buffer-limit`. Each buffer holds at most 1 MiB, so this bounds
/// the automatic buffers to about a gigabyte.
pub(crate) const MAX_BUFFER_LIMIT: u32 = 1000;

/// The most bytes `word-separators` may hold.
pub(crate) const MAX_WORD_SEPARATORS: usize = 256;

/// Why a setting cannot be used, and where in the configuration it was set.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{at}: {message}")]
pub struct SettingsError {
    /// The setting, as the user would find it in the file.
    pub at: String,
    /// What is wrong with it.
    pub message: String,
}

impl SettingsError {
    /// An error at `[options] <option>`.
    pub(crate) fn option(option: &str, message: impl Into<String>) -> SettingsError {
        SettingsError {
            at: format!("[options] {option}"),
            message: message.into(),
        }
    }
}

/// How windows, and the panes in them, are numbered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WindowOptions {
    /// The index of a session's first window, and the lowest any window takes.
    pub(crate) base_index: u32,
    /// Whether closing a window renumbers the rest from `base_index`.
    pub(crate) renumber: bool,
    /// The number of a window's first pane in layout order.
    pub(crate) pane_base_index: u32,
}

/// How paste buffers are kept and who may set the host clipboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BufferOptions {
    /// Automatic buffers kept; adding one past it deletes the oldest.
    pub(crate) limit: usize,
    /// Who may set the host terminal's clipboard.
    pub(crate) clipboard: SetClipboard,
}

/// How copy mode reads keys and words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CopyOptions {
    /// Which table a pane in copy mode looks keys up in.
    pub(crate) keys: ModeKeys,
    /// The characters that end a word for the word movements.
    pub(crate) separators: String,
    /// Whether a search that reaches one end of the copy goes on from the
    /// other.
    pub(crate) wrap_search: bool,
}

/// What new panes run and the terminal they see.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PaneDefaults {
    /// The program and arguments of a pane that names no command.
    pub(crate) command: Vec<String>,
    /// The argv[0] of the default command's program: `-` and the shell's
    /// file name while `default-command` is empty (a login shell, as tmux
    /// starts it), else `None`.
    pub(crate) arg0: Option<String>,
    /// The shell that runs a command given as one line (`default-shell`,
    /// else `$SHELL`, else `/bin/sh`).
    pub(crate) shell: String,
    /// `TERM` in every pane.
    pub(crate) term: String,
    /// Lines of scrollback a new pane keeps.
    pub(crate) history: usize,
    /// Whether a pane stays once its process exits.
    pub(crate) remain: RemainOnExit,
}

/// How windows get their names and what a client's terminal title says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NamingOptions {
    /// `automatic-rename`.
    pub(crate) automatic_rename: bool,
    /// `allow-rename`.
    pub(crate) allow_rename: bool,
    /// `set-titles-string`, parsed, while `set-titles` is on; `None` while it
    /// is off.
    pub(crate) titles: Option<Format>,
}

/// How the bells panes ring alert the clients viewing them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Bells {
    /// Which windows' bells alert their session's clients.
    pub(crate) action: BellAction,
    /// Whether an alert rings the host terminal, shows a message, or both.
    pub(crate) visual: VisualBell,
}

/// How messages are shown on a client's screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MessageSettings {
    /// What a message is shown as.
    pub(crate) kind: MessageType,
    /// Where a message's box goes.
    pub(crate) position: BoxPosition,
    /// How long a message stays, though a key takes a line down sooner;
    /// `None` keeps it until the client types a key.
    pub(crate) lasts: Option<Duration>,
}

impl MessageSettings {
    /// These settings where `overrides` leaves them, for one message.
    pub(crate) fn with(&self, overrides: &MessageOverrides) -> MessageSettings {
        MessageSettings {
            kind: overrides.kind.unwrap_or(self.kind),
            position: overrides.position.unwrap_or(self.position),
            lasts: overrides.lasts.unwrap_or(self.lasts),
        }
    }
}

/// How `display-panes` shows the pane numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PickerOptions {
    /// How long the numbers stay; `None` keeps them until a key.
    pub(crate) time: Option<Duration>,
    /// The colour of the numbers over panes other than the active one.
    pub(crate) colour: Color,
    /// The colour of the number over the active pane.
    pub(crate) active: Color,
}

/// Everything the server takes from the configuration, resolved and checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerConfig {
    /// What the keys after the prefix do.
    pub(crate) keys: KeyTable,
    /// What agents may do.
    pub(crate) policy: Policy,
    /// How borders are drawn.
    pub(crate) look: Look,
    /// How windows are numbered.
    pub(crate) windows: WindowOptions,
    /// What new panes run.
    pub(crate) panes: PaneDefaults,
    /// The size of the main pane of the `main-*` layouts.
    pub(crate) main_pane: MainPane,
    /// How messages are shown.
    pub(crate) message: MessageSettings,
    /// How the boxes that ask the person something are shown.
    pub(crate) prompt: PromptOptions,
    /// The user options formats read.
    pub(crate) user_options: UserOptions,
    /// How paste buffers are kept and who may set the host clipboard.
    pub(crate) buffers: BufferOptions,
    /// How windows are named and titles are set.
    pub(crate) naming: NamingOptions,
    /// How bells alert clients.
    pub(crate) bells: Bells,
    /// How `display-panes` shows the pane numbers.
    pub(crate) picker: PickerOptions,
    /// How sessions are sized.
    pub(crate) sizing: Sizing,
    /// How copy mode reads keys and words.
    pub(crate) copy: CopyOptions,
    /// How the status bar looks and what it shows.
    pub(crate) status: StatusOptions,
}

impl ServerConfig {
    /// Resolves `config` without side effects. `shell_env` is `$SHELL`.
    ///
    /// # Errors
    ///
    /// [`SettingsError`] naming the first option or binding that is invalid.
    pub fn resolve(
        config: &Config,
        shell_env: Option<&str>,
    ) -> Result<ServerConfig, SettingsError> {
        let options = &config.options;
        if options.base_index > MAX_BASE_INDEX {
            return Err(SettingsError::option(
                "base-index",
                format!("cannot exceed {MAX_BASE_INDEX}"),
            ));
        }
        if options.pane_base_index > MAX_BASE_INDEX {
            return Err(SettingsError::option(
                "pane-base-index",
                format!("cannot exceed {MAX_BASE_INDEX}"),
            ));
        }
        if options.escape_time > MAX_ESCAPE_TIME {
            return Err(SettingsError::option(
                "escape-time",
                format!("cannot exceed {MAX_ESCAPE_TIME}"),
            ));
        }
        if options.history_limit > MAX_HISTORY_LIMIT {
            return Err(SettingsError::option(
                "history-limit",
                format!("cannot exceed {MAX_HISTORY_LIMIT}"),
            ));
        }
        let specs = config.bindings().map_err(binding_error)?;
        let tables = config.key_tables().map_err(binding_error)?;
        let user_options = UserOptions::resolve(&config.user_options)?;
        Ok(ServerConfig {
            keys: KeyTable::from_specs(
                &options.prefix,
                &options.prefix2,
                options.repeat_time,
                options.escape_time,
                &tables,
                &specs,
            )?
            .with_mouse(options.mouse)
            .with_focus_events(options.focus_events),
            policy: Policy::from_config(&config.agents)?,
            look: look(options)?,
            windows: WindowOptions {
                base_index: options.base_index,
                renumber: options.renumber_windows,
                pane_base_index: options.pane_base_index,
            },
            panes: pane_defaults(options, shell_env)?,
            main_pane: main_pane(options)?,
            message: message_settings(options.message),
            prompt: options.prompt,
            buffers: buffer_options(options)?,
            naming: naming_options(options, &user_options)?,
            user_options,
            bells: Bells {
                action: options.bell_action,
                visual: options.visual_bell,
            },
            picker: picker_options(options)?,
            sizing: size::sizing(options)?,
            copy: copy_options(options)?,
            status: StatusOptions::resolve(options)?,
        })
    }

    /// The built-in configuration.
    ///
    /// # Panics
    ///
    /// Never: the built-in defaults are valid, which `defaults_resolve` pins.
    #[must_use]
    #[expect(
        clippy::expect_used,
        reason = "the built-in defaults are valid, which defaults_resolve pins"
    )]
    pub fn defaults(shell_env: Option<&str>) -> ServerConfig {
        ServerConfig::resolve(&Config::default(), shell_env)
            .expect("the built-in defaults are valid: pinned by defaults_resolve")
    }

    /// What the configuration grants, and which default keys the prefix took,
    /// that the user should be told about.
    #[must_use]
    pub fn warnings(&self) -> Vec<String> {
        let mut warnings = self.policy.warnings().to_vec();
        warnings.extend_from_slice(self.keys.warnings());
        warnings
    }
}

/// A configuration ready to run, and the file it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedConfig {
    /// The resolved configuration.
    pub config: ServerConfig,
    /// The file that was read; `None` when none was found and `config` is
    /// the built-in one.
    pub file: Option<PathBuf>,
}

/// Why a configuration file could not be loaded.
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    /// The file could not be read or parsed.
    #[error("{}: {source}", path.display())]
    Config {
        /// The file.
        path: PathBuf,
        /// What is wrong with it.
        source: ConfigError,
    },
    /// The file parsed but a setting in it cannot be used.
    #[error("{}: {source}", path.display())]
    Settings {
        /// The file.
        path: PathBuf,
        /// The setting at fault.
        source: SettingsError,
    },
    /// The task reading the file panicked or was cancelled.
    #[error("the configuration loader failed: {0}")]
    Task(#[from] tokio::task::JoinError),
}

/// Reads the file `source` leads to and resolves it, as the server does at
/// start and on `source-file`; the built-in configuration when none of the
/// files it lists exists. `shell_env` is `$SHELL`.
///
/// # Errors
///
/// [`LoadError`], which displays as `{path}: {problem}`, ready to show the
/// user.
pub fn load_server_config(
    source: &ConfigSource,
    shell_env: Option<&str>,
) -> Result<LoadedConfig, LoadError> {
    let found = flummux_config::load(source)
        .map_err(|FileError { path, source }| LoadError::Config { path, source })?;
    let Some(ConfigFile { path, config }) = found else {
        return Ok(LoadedConfig {
            config: ServerConfig::defaults(shell_env),
            file: None,
        });
    };
    match ServerConfig::resolve(&config, shell_env) {
        Ok(config) => Ok(LoadedConfig {
            config,
            file: Some(path),
        }),
        Err(source) => Err(LoadError::Settings { path, source }),
    }
}

/// A binding table the schema cannot flatten, as a settings error.
fn binding_error(error: ConfigError) -> SettingsError {
    match error {
        ConfigError::Invalid { at, message } => SettingsError { at, message },
        other => SettingsError {
            at: "[bindings]".to_owned(),
            message: other.to_string(),
        },
    }
}

/// How borders and highlights look, with the ripple's depth and width
/// checked.
fn look(options: &flummux_config::Options) -> Result<Look, SettingsError> {
    let depth = options.highlight_ripple_depth;
    if !(1..=MAX_RIPPLE_DEPTH).contains(&depth) {
        return Err(SettingsError::option(
            "highlight-ripple-depth",
            format!("must be from 1 to {MAX_RIPPLE_DEPTH}"),
        ));
    }
    if !(1..=depth).contains(&options.highlight_ripple_width) {
        return Err(SettingsError::option(
            "highlight-ripple-width",
            format!("must be from 1 to highlight-ripple-depth ({depth})"),
        ));
    }
    Look::from_options(options)
}

/// How paste buffers are kept, with `buffer-limit` checked.
fn buffer_options(options: &flummux_config::Options) -> Result<BufferOptions, SettingsError> {
    if !(1..=MAX_BUFFER_LIMIT).contains(&options.buffer_limit) {
        return Err(SettingsError::option(
            "buffer-limit",
            format!("must be from 1 to {MAX_BUFFER_LIMIT}"),
        ));
    }
    Ok(BufferOptions {
        limit: usize::try_from(options.buffer_limit).unwrap_or(usize::MAX),
        clipboard: options.set_clipboard,
    })
}

/// The naming options, with `set-titles-string` parsed and checked whether or
/// not `set-titles` is on, following its `E:` into the user options `user`.
fn naming_options(
    options: &flummux_config::Options,
    user: &UserOptions,
) -> Result<NamingOptions, SettingsError> {
    const OPTION: &str = "set-titles-string";
    let format = Format::parse(&options.set_titles_string, Scope::Pane, OPTION)
        .map_err(|error| SettingsError::option(OPTION, error.to_string()))?;
    if format.reaches(Variable::PaneCurrentCommand, user) {
        return Err(SettingsError::option(
            OPTION,
            "pane_current_command is not available in set-titles-string: with \
             automatic-rename on, #{window_name} follows the active pane's command",
        ));
    }
    Ok(NamingOptions {
        automatic_rename: options.automatic_rename,
        allow_rename: options.allow_rename,
        titles: options.set_titles.then_some(format),
    })
}

/// How long something shown for `millis` milliseconds lasts: `None`, until
/// a key, for 0.
pub(crate) fn lasting(millis: u32) -> Option<Duration> {
    (millis > 0).then(|| Duration::from_millis(u64::from(millis)))
}

/// How messages are shown.
fn message_settings(options: MessageOptions) -> MessageSettings {
    MessageSettings {
        kind: options.kind,
        position: options.position,
        lasts: lasting(options.display_time),
    }
}

/// How `display-panes` shows the pane numbers.
fn picker_options(options: &flummux_config::Options) -> Result<PickerOptions, SettingsError> {
    let colour = |option: &str, text: &str| {
        parse_colour(text).map_err(|message| SettingsError::option(option, message))
    };
    Ok(PickerOptions {
        time: lasting(options.display_panes_time),
        colour: colour("display-panes-colour", &options.display_panes_colour)?,
        active: colour(
            "display-panes-active-colour",
            &options.display_panes_active_colour,
        )?,
    })
}

/// How copy mode reads keys and words, with `word-separators` checked.
fn copy_options(options: &flummux_config::Options) -> Result<CopyOptions, SettingsError> {
    if options.word_separators.len() > MAX_WORD_SEPARATORS {
        return Err(SettingsError::option(
            "word-separators",
            format!("at most {MAX_WORD_SEPARATORS} bytes"),
        ));
    }
    Ok(CopyOptions {
        keys: options.mode_keys,
        separators: options.word_separators.clone(),
        wrap_search: options.wrap_search,
    })
}

/// The argv[0] that makes `shell` a login shell, as tmux and `login(1)` give
/// it: `-` and the shell's file name, or the whole string when it has none.
fn login_name(shell: &str) -> String {
    let name = std::path::Path::new(shell)
        .file_name()
        .map_or_else(|| shell.into(), |name| name.to_string_lossy());
    format!("-{name}")
}

/// The command and `TERM` new panes get, and whether they stay once their
/// process exits.
fn pane_defaults(
    options: &flummux_config::Options,
    shell_env: Option<&str>,
) -> Result<PaneDefaults, SettingsError> {
    if options.default_terminal.is_empty() {
        return Err(SettingsError::option(
            "default-terminal",
            "the terminal name cannot be empty",
        ));
    }
    let shell = [
        options.default_shell.as_str(),
        shell_env.unwrap_or_default(),
    ]
    .into_iter()
    .find(|shell| !shell.is_empty())
    .unwrap_or(FALLBACK_SHELL)
    .to_owned();
    let (command, arg0) = if options.default_command.is_empty() {
        (vec![shell.clone()], Some(login_name(&shell)))
    } else {
        (
            vec![
                shell.clone(),
                "-c".to_owned(),
                options.default_command.clone(),
            ],
            None,
        )
    };
    Ok(PaneDefaults {
        command,
        arg0,
        shell,
        term: options.default_terminal.clone(),
        history: usize::try_from(options.history_limit).unwrap_or(usize::MAX),
        remain: options.remain_on_exit,
    })
}

/// The size of the main pane, each side checked to be 1 to 65535 cells.
fn main_pane(options: &flummux_config::Options) -> Result<MainPane, SettingsError> {
    let cells = |option: &str, value: u32| match u16::try_from(value) {
        Ok(0) => Err(SettingsError::option(option, "must be at least 1")),
        Ok(cells) => Ok(cells),
        Err(_) => Err(SettingsError::option(
            option,
            format!("cannot exceed {}", u16::MAX),
        )),
    };
    Ok(MainPane {
        width: cells("main-pane-width", options.main_pane_width)?,
        height: cells("main-pane-height", options.main_pane_height)?,
    })
}

#[cfg(test)]
mod tests {
    use flummux_config::{
        Config, ConfigSource, ModeKeys, Options, PulseEffect, RippleDirection, SetClipboard,
    };
    use flummux_protocol::Color;

    use std::time::Duration;

    use super::*;

    type Edit = fn(&mut Options);

    /// The default config with the options `edit` sets, resolved.
    pub(super) fn resolve_with(
        edit: impl FnOnce(&mut Options),
    ) -> Result<ServerConfig, SettingsError> {
        let mut config = Config::default();
        edit(&mut config.options);
        ServerConfig::resolve(&config, Some("/bin/sh"))
    }

    fn panes(shell_env: Option<&str>, edit: impl FnOnce(&mut Options)) -> PaneDefaults {
        let mut config = Config::default();
        edit(&mut config.options);
        ServerConfig::resolve(&config, shell_env).unwrap().panes
    }

    fn command(shell_env: Option<&str>, edit: impl FnOnce(&mut Options)) -> Vec<String> {
        panes(shell_env, edit).command
    }

    #[test]
    fn the_default_shell_starts_as_a_login_shell() {
        let arg0 = |env, edit: Edit| panes(env, edit).arg0;
        assert_eq!(arg0(Some("/bin/zsh"), |_| ()).as_deref(), Some("-zsh"));
        assert_eq!(arg0(None, |_| ()).as_deref(), Some("-sh"));
        assert_eq!(
            arg0(Some("/bin/zsh"), |o| o.default_shell = "fish".into()).as_deref(),
            Some("-fish")
        );
        assert_eq!(
            arg0(Some("/bin/zsh"), |o| o.default_shell =
                "/usr/local/bin/bash".into())
            .as_deref(),
            Some("-bash")
        );
        assert_eq!(
            arg0(Some("/bin/zsh"), |o| o.default_command = "htop".into()),
            None
        );
    }

    #[test]
    fn login_name_follows_tmux() {
        assert_eq!(login_name("/bin/zsh"), "-zsh");
        assert_eq!(login_name("zsh"), "-zsh");
        assert_eq!(login_name("/"), "-/");
    }

    #[test]
    fn default_command_rules() {
        assert_eq!(command(Some("/bin/zsh"), |_| ()), ["/bin/zsh"]);
        assert_eq!(command(None, |_| ()), ["/bin/sh"]);
        assert_eq!(command(Some(""), |_| ()), ["/bin/sh"]);
        let both = |o: &mut Options| {
            o.default_shell = "/bin/bash".into();
            o.default_command = "htop -d 5".into();
        };
        assert_eq!(
            command(Some("/bin/zsh"), both),
            ["/bin/bash", "-c", "htop -d 5"]
        );
        let only_command = |o: &mut Options| o.default_command = "htop".into();
        assert_eq!(
            command(Some("/bin/zsh"), only_command),
            ["/bin/zsh", "-c", "htop"]
        );
    }

    #[test]
    fn the_shell_is_the_default_commands_shell() {
        let bash = resolve_with(|o| o.default_shell = "/bin/bash".into()).unwrap();
        assert_eq!(bash.panes.shell, "/bin/bash");
        let env = ServerConfig::resolve(&Config::default(), Some("/bin/zsh")).unwrap();
        assert_eq!(env.panes.shell, "/bin/zsh");
        let fallback = ServerConfig::resolve(&Config::default(), None).unwrap();
        assert_eq!(fallback.panes.shell, "/bin/sh");
    }

    #[test]
    fn empty_default_terminal_is_an_error() {
        let err = resolve_with(|o| o.default_terminal.clear()).unwrap_err();
        assert_eq!(err.at, "[options] default-terminal");
        let ok = resolve_with(|o| o.default_terminal = "tmux-256color".into()).unwrap();
        assert_eq!(ok.panes.term, "tmux-256color");
    }

    #[test]
    fn errors_carry_location() {
        let cases: [(&str, Edit); 6] = [
            ("[options] pane-border-style", |o| {
                o.pane_border_style = "fg=grene".into();
            }),
            ("[options] pane-active-border-style", |o| {
                o.pane_active_border_style = "bold,wobbly".into();
            }),
            ("[options] pane-highlight-colour", |o| {
                o.pane_highlight_colour = "#12".into();
            }),
            ("[options] highlight-pane-colour", |o| {
                o.highlight_pane_colour = "bleu".into();
            }),
            ("[options] display-panes-colour", |o| {
                o.display_panes_colour = "bleu".into();
            }),
            ("[options] display-panes-active-colour", |o| {
                o.display_panes_active_colour = "colour256".into();
            }),
        ];
        for (at, edit) in cases {
            let err = resolve_with(edit).unwrap_err();
            assert_eq!(err.at, at);
            assert_ne!(err.message, "");
        }
    }

    #[test]
    fn key_table_errors_keep_their_origin() {
        let err = resolve_with(|o| o.prefix = "C-Up".into()).unwrap_err();
        assert_eq!(err.at, "[options] prefix");
    }

    #[test]
    fn options_reach_the_parts() {
        let config = resolve_with(|o| {
            o.base_index = 3;
            o.renumber_windows = true;
            o.pane_base_index = 2;
            o.pane_highlight_pulse = vec![PulseEffect::Brightness];
        })
        .unwrap();
        assert_eq!(
            config.windows,
            WindowOptions {
                base_index: 3,
                renumber: true,
                pane_base_index: 2,
            }
        );
        let pulse = config.look.pulse;
        assert!(!pulse.colour && pulse.brightness);
    }

    #[test]
    fn ripple_options_default_and_range() {
        let ripple = |edit: Edit| {
            resolve_with(edit).map(|config| {
                let ripple = config.look.pulse.ripple;
                ripple.map(|ripple| (ripple.depth, ripple.width, ripple.colour))
            })
        };
        assert_eq!(ripple(|_| ()), Ok(Some((4, 2, Color::Indexed(5)))));
        assert_eq!(ripple(|o| o.pane_highlight_pulse.clear()), Ok(None));
        let widest = |o: &mut Options| {
            o.highlight_ripple_depth = 10;
            o.highlight_ripple_width = 10;
        };
        assert_eq!(ripple(widest), Ok(Some((10, 10, Color::Indexed(5)))));
        let at = |edit: Edit| resolve_with(edit).map_err(|err| err.at);
        let depth = Err("[options] highlight-ripple-depth".to_owned());
        let width = Err("[options] highlight-ripple-width".to_owned());
        assert_eq!(at(|o| o.highlight_ripple_depth = 0).map(drop), depth);
        assert_eq!(at(|o| o.highlight_ripple_depth = 11).map(drop), depth);
        assert_eq!(at(|o| o.highlight_ripple_width = 0).map(drop), width);
        assert_eq!(at(|o| o.highlight_ripple_width = 5).map(drop), width);
        let narrow = |o: &mut Options| {
            o.highlight_ripple_depth = 1;
            o.highlight_ripple_width = 2;
        };
        assert_eq!(at(narrow).map(drop), width);
    }

    #[test]
    fn ripple_depth_stops_at_one_pulse_period() {
        let at = |edit: Edit| resolve_with(edit).map_err(|err| err.at);
        let depth = Err("[options] highlight-ripple-depth".to_owned());
        assert_eq!(at(|o| o.highlight_ripple_depth = 11).map(drop), depth);
    }

    #[test]
    fn ripple_direction_reaches_the_look() {
        let direction = |edit: Edit| {
            resolve_with(edit).map(|config| config.look.pulse.ripple.map(|r| r.direction))
        };
        assert_eq!(direction(|_| ()), Ok(Some(RippleDirection::In)));
        let out = |o: &mut Options| o.highlight_ripple_direction = RippleDirection::Out;
        assert_eq!(direction(out), Ok(Some(RippleDirection::Out)));
        let both = |o: &mut Options| o.highlight_ripple_direction = RippleDirection::Both;
        assert_eq!(direction(both), Ok(Some(RippleDirection::Both)));
    }

    #[test]
    fn set_titles_string_is_a_pane_format_without_the_current_command() {
        let resolve = |text: &str| {
            ServerConfig::resolve(&flummux_config::parse(text).unwrap(), Some("/bin/sh"))
        };
        assert_eq!(resolve("").unwrap().naming.titles, None);
        assert!(
            resolve("[options]\nset-titles = true")
                .unwrap()
                .naming
                .titles
                .is_some()
        );
        let bad = resolve("[options]\nset-titles-string = \"#{nope}\"").unwrap_err();
        assert_eq!(
            bad.to_string(),
            "[options] set-titles-string: unknown format variable: nope"
        );
        let costly =
            resolve("[options]\nset-titles-string = \"#{pane_current_command}\"").unwrap_err();
        assert_eq!(
            costly.to_string(),
            "[options] set-titles-string: pane_current_command is not available in set-titles-string: with automatic-rename on, #{window_name} follows the active pane's command"
        );
        let off = resolve("[options]\nautomatic-rename = false\nallow-rename = true")
            .unwrap()
            .naming;
        assert!(!off.automatic_rename && off.allow_rename);
    }

    #[test]
    fn a_title_may_expand_a_user_option_that_does_not_reach_the_current_command() {
        let resolve = |user: &str| {
            let text = format!(
                "[options]\nset-titles-string = \"#{{E:@title}}\"\n[user-options]\n{user}\n"
            );
            ServerConfig::resolve(&flummux_config::parse(&text).unwrap(), Some("/bin/sh"))
        };
        for loads in [
            "title = \"#{session_name}\"",
            "",
            "title = \"#{E:@other}\"\nother = \"#{E:@title}\"",
            "title = \"#1e1e2e\"",
        ] {
            assert!(resolve(loads).is_ok(), "{loads:?}");
        }
        let refused = "[options] set-titles-string: pane_current_command is not available in set-titles-string: with automatic-rename on, #{window_name} follows the active pane's command";
        for reaching in [
            "title = \"#{pane_current_command}\"",
            "title = \"#{E:@inner}\"\ninner = \"#{=5:pane_current_command}\"",
        ] {
            assert_eq!(
                resolve(reaching).unwrap_err().to_string(),
                refused,
                "{reaching:?}"
            );
        }
    }

    #[test]
    fn warnings_are_exposed() {
        let mut config = Config::default();
        config.agents.allow = vec!["pane.focus".to_owned()];
        let resolved = ServerConfig::resolve(&config, None).unwrap();
        assert_eq!(resolved.warnings().len(), 1);
        assert_eq!(ServerConfig::defaults(None).warnings(), [] as [String; 0]);
    }

    #[test]
    fn defaults_resolve() {
        let resolved = ServerConfig::resolve(&Config::default(), Some("/bin/sh")).unwrap();
        assert_eq!(resolved, ServerConfig::defaults(Some("/bin/sh")));
        assert_eq!(
            resolved.status.position,
            Some(flummux_config::StatusPosition::Bottom)
        );
    }

    #[test]
    fn declared_key_tables_resolve_even_when_empty() {
        let config =
            flummux_config::parse("[key-tables.empty]\n[key-tables.t]\nh = \"new-window\"")
                .unwrap();
        let keys = ServerConfig::resolve(&config, Some("/bin/sh"))
            .unwrap()
            .keys;
        assert!(keys.table_named("empty").is_some());
        assert!(keys.table_named("t").is_some());
        assert_eq!(keys.table_named("u"), None);
        let config = flummux_config::parse("[key-tables.root]").unwrap();
        let err = ServerConfig::resolve(&config, Some("/bin/sh")).unwrap_err();
        assert_eq!(err.at, "[key-tables.root]");
    }

    fn load_text(text: &str) -> (String, Result<LoadedConfig, LoadError>) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, text).unwrap();
        let source = ConfigSource::Explicit(path.clone());
        let loaded = load_server_config(&source, Some("/bin/sh"));
        (path.display().to_string(), loaded)
    }

    #[test]
    fn load_server_config_reads_and_resolves() {
        let (path, loaded) = load_text("[options]\nbase-index = 1\npane-base-index = 2\n");
        let LoadedConfig { config, file } = loaded.unwrap();
        let windows = config.windows;
        assert_eq!((windows.base_index, windows.pane_base_index), (1, 2));
        assert_eq!(file, Some(path.into()));
    }

    #[test]
    fn load_server_config_errors_name_the_file_once() {
        let (path, syntax) = load_text("[options\n");
        let syntax = syntax.unwrap_err().to_string();
        assert!(syntax.starts_with(&format!("{path}: ")), "{syntax}");
        assert_eq!(syntax.matches(&path).count(), 1, "{syntax}");

        let (path, setting) = load_text("[options]\ndefault-terminal = \"\"\n");
        assert_eq!(
            setting.unwrap_err().to_string(),
            format!("{path}: [options] default-terminal: the terminal name cannot be empty")
        );

        let missing = ConfigSource::Explicit("/nonexistent/flummux.toml".into());
        let err = load_server_config(&missing, None).unwrap_err().to_string();
        assert!(
            err.starts_with("/nonexistent/flummux.toml: cannot read: "),
            "{err}"
        );
    }

    #[test]
    fn no_config_file_is_the_defaults() {
        let source = ConfigSource::Search(vec!["/nonexistent/flummux.toml".into()]);
        let loaded = load_server_config(&source, Some("/bin/sh")).unwrap();
        assert_eq!(loaded.config, ServerConfig::defaults(Some("/bin/sh")));
        assert_eq!(loaded.file, None);
    }

    #[test]
    fn an_error_names_the_file_that_was_found() {
        let dir = tempfile::tempdir().unwrap();
        let [a, b] = ["a.toml", "b.toml"].map(|name| dir.path().join(name));
        std::fs::write(&b, "[options]\ndefault-terminal = \"\"\n").unwrap();
        let source = ConfigSource::Search(vec![a, b.clone()]);
        let err = load_server_config(&source, Some("/bin/sh")).unwrap_err();
        assert_eq!(
            err.to_string(),
            format!(
                "{}: [options] default-terminal: the terminal name cannot be empty",
                b.display()
            )
        );
    }

    #[test]
    fn base_index_and_pane_base_index_above_i32_max_are_rejected() {
        type SetIndex = fn(&mut Options, u32);
        let cases: [(&str, SetIndex); 2] = [
            ("[options] base-index", |o, n| o.base_index = n),
            ("[options] pane-base-index", |o, n| o.pane_base_index = n),
        ];
        for (at, set) in cases {
            let at_limit = resolve_with(|o| set(o, i32::MAX.unsigned_abs()));
            assert!(at_limit.is_ok(), "{at}");
            let err = resolve_with(|o| set(o, i32::MAX.unsigned_abs() + 1)).unwrap_err();
            assert_eq!(err.at, at);
        }
    }

    #[test]
    fn message_options_reach_the_server() {
        let default = resolve_with(|_| {}).unwrap().message;
        let expected = MessageSettings {
            kind: MessageType::Box,
            position: BoxPosition::TopRight,
            lasts: Some(Duration::from_millis(750)),
        };
        assert_eq!(default, expected);
        let until_key = resolve_with(|o| o.message.display_time = 0).unwrap();
        assert_eq!(until_key.message.lasts, None);
    }

    #[test]
    fn a_line_message_with_a_position_loads_without_a_warning() {
        let (_, loaded) = load_text(
            "[options.message]\ntype = \"line\"\nposition = \"bottom-left\"\ndisplay-time = 2000\n",
        );
        let config = loaded.unwrap().config;
        let expected = MessageSettings {
            kind: MessageType::Line,
            position: BoxPosition::BottomLeft,
            lasts: Some(Duration::from_millis(2000)),
        };
        assert_eq!(config.message, expected);
        assert_eq!(config.warnings(), [""; 0]);
    }

    #[test]
    fn display_panes_options_reach_the_picker() {
        let default = resolve_with(|_| {}).unwrap().picker;
        let expected = PickerOptions {
            time: Some(Duration::from_millis(1000)),
            colour: Color::Indexed(4),
            active: Color::Indexed(1),
        };
        assert_eq!(default, expected);
        let set = resolve_with(|o| {
            o.display_panes_time = 0;
            o.display_panes_colour = "#102030".into();
            o.display_panes_active_colour = "brightgreen".into();
        })
        .unwrap()
        .picker;
        let expected = PickerOptions {
            time: None,
            colour: Color::Rgb(0x10, 0x20, 0x30),
            active: Color::Indexed(10),
        };
        assert_eq!(set, expected);
    }

    #[test]
    fn escape_time_above_ten_seconds_is_rejected() {
        assert!(resolve_with(|o| o.escape_time = 10_000).is_ok());
        let err = resolve_with(|o| o.escape_time = 10_001).unwrap_err();
        assert_eq!(err.at, "[options] escape-time");
    }

    #[test]
    fn history_limit_reaches_new_panes_and_is_capped() {
        assert_eq!(resolve_with(|_| {}).unwrap().panes.history, 2000);
        let set = resolve_with(|o| o.history_limit = 1_000_000).unwrap();
        assert_eq!(set.panes.history, 1_000_000);
        let err = resolve_with(|o| o.history_limit = 1_000_001).unwrap_err();
        assert_eq!(err.at, "[options] history-limit");
    }

    #[test]
    fn buffer_options_default_to_tmux() {
        let config = resolve_with(|_| {}).unwrap();
        assert_eq!(config.buffers.limit, 50);
        assert_eq!(config.buffers.clipboard, SetClipboard::External);
        let off = resolve_with(|o| o.set_clipboard = SetClipboard::Off).unwrap();
        assert_eq!(off.buffers.clipboard, SetClipboard::Off);
    }

    #[test]
    fn copy_options_are_resolved_and_checked() {
        let cfg = resolve_with(|o| {
            o.mode_keys = ModeKeys::Vi;
            o.word_separators = " -".into();
        })
        .unwrap();
        assert_eq!(cfg.copy.keys, ModeKeys::Vi);
        assert_eq!(cfg.copy.separators, " -");
        assert_eq!(
            resolve_with(|o| o.word_separators = "-".repeat(256))
                .unwrap()
                .copy
                .separators
                .len(),
            256
        );
        let err = resolve_with(|o| o.word_separators = "-".repeat(257)).unwrap_err();
        assert!(
            err.to_string()
                .contains("word-separators: at most 256 bytes"),
            "{err}"
        );
        let err = resolve_with(|o| o.mode_style = "bg=nope".into()).unwrap_err();
        assert!(err.to_string().contains("mode-style"), "{err}");
    }

    #[test]
    fn search_options_are_resolved_and_checked() {
        let cfg = resolve_with(|o| o.wrap_search = false).unwrap();
        assert!(!cfg.copy.wrap_search);
        assert!(resolve_with(|_| {}).unwrap().copy.wrap_search);
        let look = resolve_with(|_| {}).unwrap().look;
        assert_eq!(
            (look.copy_match.fg, look.copy_match.bg),
            (Color::Indexed(0), Color::Indexed(6))
        );
        assert_eq!(
            (look.copy_current_match.fg, look.copy_current_match.bg),
            (Color::Indexed(0), Color::Indexed(5))
        );
        assert_eq!(look.copy_match, Look::default().copy_match);
        assert_eq!(look.copy_current_match, Look::default().copy_current_match);
        for name in ["copy-mode-match-style", "copy-mode-current-match-style"] {
            let err = resolve_with(|o| match name {
                "copy-mode-match-style" => o.copy_mode_match_style = "bg=nope".into(),
                _ => o.copy_mode_current_match_style = "bg=nope".into(),
            })
            .unwrap_err();
            assert!(err.to_string().contains(name), "{err}");
        }
    }

    #[test]
    fn the_default_mode_style_is_black_on_yellow() {
        let cfg = resolve_with(|_| {}).unwrap();
        assert_eq!(cfg.look.mode, Look::default().mode);
        assert_eq!(
            (cfg.look.mode.fg, cfg.look.mode.bg),
            (Color::Indexed(0), Color::Indexed(3))
        );
    }

    #[test]
    fn buffer_limit_must_be_from_1_to_1000() {
        for bad in [0, 1001] {
            let err = resolve_with(|o| o.buffer_limit = bad).unwrap_err();
            assert_eq!(
                err.to_string(),
                "[options] buffer-limit: must be from 1 to 1000"
            );
        }
        for good in [1, 1000] {
            let config = resolve_with(|o| o.buffer_limit = good).unwrap();
            assert_eq!(config.buffers.limit, usize::try_from(good).unwrap());
        }
    }

    #[test]
    fn main_pane_sizes_reach_the_layouts_and_are_checked() {
        let set = resolve_with(|o| {
            o.main_pane_width = 50;
            o.main_pane_height = 10;
        })
        .unwrap();
        assert_eq!((set.main_pane.width, set.main_pane.height), (50, 10));
        let default = resolve_with(|_| {}).unwrap();
        assert_eq!(
            (default.main_pane.width, default.main_pane.height),
            (80, 24)
        );
        assert!(resolve_with(|o| o.main_pane_width = 65_535).is_ok());
        for (width, message) in [
            (0u32, "must be at least 1"),
            (65_536, "cannot exceed 65535"),
        ] {
            let err = resolve_with(|o| o.main_pane_width = width).unwrap_err();
            assert_eq!(err.at, "[options] main-pane-width");
            assert_eq!(err.message, message);
        }
        let err = resolve_with(|o| o.main_pane_height = 0).unwrap_err();
        assert_eq!(err.at, "[options] main-pane-height");
        let err = resolve_with(|o| o.main_pane_height = 65_536).unwrap_err();
        assert_eq!(err.at, "[options] main-pane-height");
    }

    #[test]
    fn warnings_join_policy_and_prefix_clashes() {
        let mut config = Config::default();
        config.agents.allow = vec!["pane.focus".to_owned()];
        config.options.prefix = "c".to_owned();
        let warnings = ServerConfig::resolve(&config, None).unwrap().warnings();
        assert_eq!(warnings.len(), 2);
        assert!(
            warnings
                .iter()
                .any(|w| w.starts_with("prefix \"c\" is also"))
        );
    }
}
