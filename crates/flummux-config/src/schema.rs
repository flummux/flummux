//! The shape of the configuration file and its defaults.

use std::collections::BTreeMap;

use serde::Deserialize;

/// A parsed configuration file laid over the defaults.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// The `[options]` table.
    pub options: Options,
    /// The `[agents]` table.
    pub agents: Agents,
    /// The `[user-options]` table: named strings formats read as `#{@name}`.
    #[serde(rename = "user-options")]
    pub user_options: BTreeMap<String, String>,
    pub(crate) actions: toml::Table,
    pub(crate) bindings: toml::Table,
    #[serde(rename = "root-bindings")]
    pub(crate) root_bindings: toml::Table,
    #[serde(rename = "key-tables")]
    pub(crate) key_tables: toml::Table,
}

/// The `[options]` table.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is a separate option of the flat [options] table, set on its own"
)]
pub struct Options {
    /// Prefix key.
    pub prefix: String,
    /// Second prefix key, or `none`.
    pub prefix2: String,
    /// Milliseconds a repeatable binding stays live; 0 turns repeat off.
    pub repeat_time: u32,
    /// Milliseconds a lone Escape is held to tell it from the start of a
    /// key sequence; the server holds it at least 1. At most 10000.
    pub escape_time: u32,
    /// Whether flummux itself acts on the mouse: it focuses panes, drags
    /// borders, selects and scrolls. Programs that ask for the mouse get it
    /// either way.
    pub mouse: bool,
    /// Whether the host terminal reports gaining and losing focus, and panes
    /// that ask are told. The terminal may be asked to report it without this,
    /// for [`NotificationWhen::Unfocused`], but then no pane is told.
    pub focus_events: bool,
    /// Lines of scrollback each new pane keeps. At most 1000000.
    pub history_limit: u32,
    /// Index of the first window.
    pub base_index: u32,
    /// Renumber windows when one closes.
    pub renumber_windows: bool,
    /// Shell for new panes; empty means `$SHELL`, else `/bin/sh`.
    pub default_shell: String,
    /// Command for new panes; empty runs the shell.
    pub default_command: String,
    /// `TERM` inside panes.
    pub default_terminal: String,
    /// Columns of the main pane in `main-vertical` layouts. 1 to 65535.
    pub main_pane_width: u32,
    /// Rows of the main pane in `main-horizontal` layouts. 1 to 65535.
    pub main_pane_height: u32,
    /// Style of inactive pane borders.
    pub pane_border_style: String,
    /// Style of the active pane's border.
    pub pane_active_border_style: String,
    /// Characters used to draw pane borders.
    pub pane_border_lines: BorderLines,
    /// Border colour of a pane an agent created (steady, after an opening
    /// pulse) and of a pane an agent is typing into (a pulse).
    pub pane_highlight_colour: String,
    /// Effects of the pulse that marks a pane an agent created or is typing
    /// into; an empty list keeps the border steady instead.
    pub pane_highlight_pulse: Vec<PulseEffect>,
    /// Border colour of a pane `highlight-pane` pulses; it uses the effects
    /// of `pane-highlight-pulse`.
    pub highlight_pane_colour: String,
    /// Rings from a pane's edge the `ripple` effect travels, in or out;
    /// from 1 to 10.
    pub highlight_ripple_depth: u16,
    /// Rings the `ripple` effect tints at once, its front and the trail
    /// behind it; from 1 to `highlight-ripple-depth`.
    pub highlight_ripple_width: u16,
    /// Which way the `ripple` effect moves from a pane's edge: in across
    /// the pane, out across its neighbours, or both.
    pub highlight_ripple_direction: RippleDirection,
    /// Who may set the host terminal's clipboard.
    pub set_clipboard: SetClipboard,
    /// Automatic paste buffers kept; from 1 to 1000.
    pub buffer_limit: u32,
    /// Whether a window not named by hand or by a program takes the name of
    /// its active pane's foreground command.
    pub automatic_rename: bool,
    /// Whether a program may name its window with `ESC k`.
    pub allow_rename: bool,
    /// Whether each client's terminal title follows `set-titles-string`.
    pub set_titles: bool,
    /// The format of the terminal title while `set-titles` is on, for the
    /// client's current pane.
    pub set_titles_string: String,
    /// What happens to a pane whose process exits: it closes, or it stays,
    /// showing how the process ended.
    pub remain_on_exit: RemainOnExit,
    /// Which windows' bells alert the clients viewing their session.
    pub bell_action: BellAction,
    /// How a bell alerts a client: a bell on the host terminal, a message,
    /// or both.
    pub visual_bell: VisualBell,
    /// The number of a window's first pane in layout order, as `pane_index`
    /// shows it. At most 2147483647.
    pub pane_base_index: u32,
    /// Milliseconds `display-panes` shows the pane numbers unless a key is
    /// typed first; 0 keeps them until a key is typed.
    pub display_panes_time: u32,
    /// Colour of the numbers `display-panes` shows over panes other than the
    /// active one, and of the labels of such panes and windows in the preview
    /// of `choose-tree`.
    pub display_panes_colour: String,
    /// Colour of the number `display-panes` shows over the active pane, and of
    /// the label of the active pane or window in the preview of `choose-tree`.
    pub display_panes_active_colour: String,
    /// Size of a session created without a client to fit, as `COLSxROWS`.
    pub default_size: String,
    /// Which of a session's attached clients its size follows.
    pub window_size: WindowSize,
    /// Whether a window is sized only by the clients that show it; flummux
    /// always does so, and `false` is refused.
    pub aggressive_resize: bool,
    /// Which key table copy mode looks keys up in: `copy-mode` (emacs) or
    /// `copy-mode-vi`.
    pub mode_keys: ModeKeys,
    /// Style of the selection in copy mode.
    pub mode_style: String,
    /// Characters that end a word for copy mode's word movements; at most
    /// 256 bytes.
    pub word_separators: String,
    /// Whether attached clients show the status bar.
    pub status: Status,
    /// Which row of the terminal the status bar takes.
    pub status_position: StatusPosition,
    /// Seconds between the status bar's ticks, which read the time and run
    /// its `#()` commands; 0 ticks once only. At most 86400.
    pub status_interval: u32,
    /// Style of the status bar.
    pub status_style: String,
    /// Status format drawn on the left of the status bar.
    pub status_left: String,
    /// Cells the left of the status bar may take. At most 32767.
    pub status_left_length: u32,
    /// Status format drawn on the right of the status bar.
    pub status_right: String,
    /// Cells the right of the status bar may take. At most 32767.
    pub status_right_length: u32,
    /// Status format of each window's entry in the status bar's window list.
    pub window_status_format: String,
    /// Status format of the current window's entry in the window list.
    pub window_status_current_format: String,
    /// Status format drawn between two entries of the window list.
    pub window_status_separator: String,
    /// Whether a copy-mode search that reaches one end of the history goes
    /// on from the other.
    pub wrap_search: bool,
    /// Style of the search matches on show in copy mode.
    pub copy_mode_match_style: String,
    /// Style of the search match that holds the copy-mode cursor.
    pub copy_mode_current_match_style: String,
    /// The `[options.message]` table.
    pub message: MessageOptions,
    /// The `[options.prompt]` table.
    pub prompt: PromptOptions,
    /// The `[options.notifications]` table.
    pub notifications: NotificationOptions,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            prefix: "C-b".into(),
            prefix2: "none".into(),
            repeat_time: 500,
            escape_time: 10,
            mouse: false,
            focus_events: false,
            history_limit: 2000,
            base_index: 0,
            renumber_windows: false,
            default_shell: String::new(),
            default_command: String::new(),
            default_terminal: "xterm-256color".into(),
            main_pane_width: 80,
            main_pane_height: 24,
            pane_border_style: "default".into(),
            pane_active_border_style: "fg=green".into(),
            pane_border_lines: BorderLines::Single,
            pane_highlight_colour: "yellow".into(),
            pane_highlight_pulse: vec![
                PulseEffect::Colour,
                PulseEffect::Brightness,
                PulseEffect::Ripple,
            ],
            highlight_pane_colour: "magenta".into(),
            highlight_ripple_depth: 4,
            highlight_ripple_width: 2,
            highlight_ripple_direction: RippleDirection::default(),
            set_clipboard: SetClipboard::External,
            buffer_limit: 50,
            automatic_rename: true,
            allow_rename: false,
            set_titles: false,
            set_titles_string: "#{session_name}:#{window_index}:#{window_name} - \"#{pane_title}\""
                .into(),
            remain_on_exit: RemainOnExit::Off,
            bell_action: BellAction::Any,
            visual_bell: VisualBell::Off,
            pane_base_index: 0,
            display_panes_time: 1000,
            display_panes_colour: "blue".into(),
            display_panes_active_colour: "red".into(),
            default_size: "80x24".into(),
            window_size: WindowSize::Smallest,
            aggressive_resize: true,
            mode_keys: ModeKeys::Emacs,
            mode_style: "bg=yellow,fg=black".into(),
            word_separators: "!\"#$%&'()*+,-./:;<=>?@[\\]^`{|}~".into(),
            status: Status::On,
            status_position: StatusPosition::Bottom,
            status_interval: 15,
            status_style: "bg=green,fg=black".into(),
            status_left: "[#S] ".into(),
            status_left_length: 10,
            status_right: "#{?pane_title,\"#{=21:pane_title}\" ,}%H:%M %d-%b-%y".into(),
            status_right_length: 40,
            window_status_format: WINDOW_STATUS_FORMAT.into(),
            window_status_current_format: WINDOW_STATUS_FORMAT.into(),
            window_status_separator: " ".into(),
            wrap_search: true,
            copy_mode_match_style: "bg=cyan,fg=black".into(),
            copy_mode_current_match_style: "bg=magenta,fg=black".into(),
            message: MessageOptions::default(),
            prompt: PromptOptions::default(),
            notifications: NotificationOptions::default(),
        }
    }
}

const WINDOW_STATUS_FORMAT: &str =
    "#{?window_highlight_flag,#[reverse],}#I:#W#{?window_flags,#{window_flags}, }";

/// The `[options.message]` table: how messages are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct MessageOptions {
    /// What a message is shown as, named `type` in the file. A box that does
    /// not fit the client's terminal is shown as a line.
    #[serde(rename = "type")]
    pub kind: MessageType,
    /// Where a message's box goes. Valid but unused when `kind` is
    /// [`MessageType::Line`].
    pub position: BoxPosition,
    /// Milliseconds a message stays on screen; 0 keeps it until a key is
    /// typed. A key takes a [`MessageType::Line`] down before then too, but
    /// not a [`MessageType::Box`].
    pub display_time: u32,
}

impl Default for MessageOptions {
    fn default() -> Self {
        Self {
            kind: MessageType::Box,
            position: BoxPosition::TopRight,
            display_time: 750,
        }
    }
}

/// What a message is shown as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageType {
    /// A box over the panes.
    Box,
    /// One row of the client's terminal, as in tmux: the status bar's, or
    /// the last when there is no bar.
    Line,
}

/// The `[options.prompt]` table: how the boxes that ask the person something
/// are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct PromptOptions {
    /// Where a prompt goes. One that does not fit there is centred.
    pub position: BoxPosition,
    /// Whether the box of an agent's question closes once its client shows
    /// the agent's pane.
    pub close_question_in_view: bool,
}

impl Default for PromptOptions {
    fn default() -> Self {
        Self {
            position: BoxPosition::Center,
            close_question_in_view: true,
        }
    }
}

/// The `[options.notifications]` table: how the person is told that an agent
/// waits for them or has finished, and whether programs in panes may tell
/// them something too. The ways out are independent.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct NotificationOptions {
    /// The escape sequence each attached client writes to its terminal.
    pub terminal: NotificationTerminal,
    /// A program and its first arguments, which the server runs once for each
    /// notification, with the title and the text as two more arguments. Empty
    /// runs nothing.
    pub command: Vec<String>,
    /// Whether the terminal of each attached client rings its bell for news of
    /// an agent. It does not ring for a program's notification.
    pub bell: bool,
    /// When notifications are sent.
    pub when: NotificationWhen,
    /// Whether a program in a pane may send a notification with OSC 9, OSC 99
    /// or OSC 777.
    pub allow_programs: bool,
}

impl Default for NotificationOptions {
    fn default() -> Self {
        Self {
            terminal: NotificationTerminal::Off,
            command: Vec::new(),
            bell: true,
            when: NotificationWhen::Unfocused,
            allow_programs: false,
        }
    }
}

/// The escape sequence that shows a notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NotificationTerminal {
    /// None: the terminal shows no notification.
    Off,
    /// OSC 9, which has no title of its own.
    Osc9,
    /// OSC 99.
    Osc99,
    /// OSC 777.
    Osc777,
}

/// When notifications are sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NotificationWhen {
    /// While no attached client's terminal has said that it has focus.
    Unfocused,
    /// Whatever has focus.
    Always,
}

/// Where a floating box goes on a client's terminal. Every position but
/// `Center` stays clear of the status bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BoxPosition {
    /// The top-left corner.
    TopLeft,
    /// The top edge, centred across it.
    Top,
    /// The top-right corner.
    TopRight,
    /// The middle of the whole terminal.
    Center,
    /// The bottom-left corner.
    BottomLeft,
    /// The bottom edge, centred across it.
    Bottom,
    /// The bottom-right corner.
    BottomRight,
}

/// Whether the status bar is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    /// Every attached client with at least two rows shows the bar.
    On,
    /// No client shows the bar.
    Off,
}

/// Which row of the terminal the status bar takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StatusPosition {
    /// The first row.
    Top,
    /// The last row.
    Bottom,
}

/// Line-drawing set for pane borders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BorderLines {
    /// Thin single lines.
    Single,
    /// Double lines.
    Double,
    /// Heavy lines.
    Heavy,
    /// ASCII `|-+`.
    Simple,
}

/// Whether a pane stays once its process exits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RemainOnExit {
    /// The pane closes.
    Off,
    /// The pane stays.
    On,
    /// The pane stays unless the process exited with status 0.
    Failed,
    /// The pane stays, and a key typed into it closes it.
    Key,
    /// As `Failed`, and a key typed into the pane closes it.
    FailedKey,
}

/// Which windows' bells alert the clients viewing their session, judged
/// against the session's active window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BellAction {
    /// Every window's.
    Any,
    /// No window's: bells are dropped.
    #[serde(rename = "none")]
    Ignored,
    /// The active window's only.
    Current,
    /// Every window's but the active one's.
    Other,
}

/// How a bell alerts a client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VisualBell {
    /// A bell on the host terminal.
    Off,
    /// A message on the client's screen instead.
    On,
    /// Both.
    Both,
}

/// Which of a session's attached clients its size follows, per dimension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WindowSize {
    /// The smallest of them, so every client shows the whole window.
    Smallest,
    /// The largest of them.
    Largest,
    /// The one used (a key, a paste or a mouse button) or attached most
    /// recently.
    Latest,
    /// None: the session keeps the size it was created at.
    Manual,
}

/// One effect of the pane highlight pulse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PulseEffect {
    /// Flash the highlight colour.
    Colour,
    /// Brighten the pane.
    Brightness,
    /// Ripple a requested highlight from the pane's edge, in the direction
    /// `highlight-ripple-direction` sets.
    Ripple,
}

/// Which way the `ripple` effect moves from a pane's edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RippleDirection {
    /// Inward, across the pane's own cells.
    #[default]
    In,
    /// Outward, across the cells of the panes around it.
    Out,
    /// Inward and outward at once, the two waves moving apart.
    Both,
}

/// Who may set the host terminal's clipboard, with OSC 52.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SetClipboard {
    /// A person's command and a program in a pane, which sets it by writing
    /// OSC 52.
    On,
    /// A person's command only: OSC 52 from a pane's program is ignored.
    #[default]
    External,
    /// Nothing: the host clipboard is never set.
    Off,
}

/// Which keys copy mode uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ModeKeys {
    /// Emacs keys: the `copy-mode` table.
    #[default]
    Emacs,
    /// Vi keys: the `copy-mode-vi` table.
    Vi,
}

/// Which panes an agent may type into.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum InputMode {
    /// Only panes the agent owns.
    OwnPanes,
    /// Own panes freely, others after the user confirms.
    Confirm,
    /// Any pane.
    Any,
}

/// Whether an agent's processes may use the command line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CommandLineAccess {
    /// Every command line of theirs is refused, one that only reads included.
    Deny,
    /// They run any command, as the user.
    Allow,
}

/// The `[agents]` table: what agents may do through the agent interface, and
/// whether their processes may use the command line instead.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Agents {
    /// Command kinds agents may run.
    pub allow: Vec<String>,
    /// Command kinds that need the user's confirmation.
    pub request: Vec<String>,
    /// Command kinds agents are refused.
    pub deny: Vec<String>,
    /// Which panes agents may send input to.
    pub input: InputMode,
    /// Whether an agent's processes, and those in the panes it created, may
    /// run `flummux` commands. The rest of this table never applies to such a
    /// command.
    pub command_line: CommandLineAccess,
    /// The most panes one agent may have created and still open at once; 0
    /// lets agents create none.
    pub pane_limit: u32,
    /// Milliseconds the user has to answer a confirmation prompt, counted
    /// from when a client shows it. From 5000 to 600000.
    pub confirm_timeout: u32,
    /// Warn when the file grants agents dangerous actions, `input = "any"` or
    /// `command-line = "allow"`.
    pub warning: bool,
}

impl Default for Agents {
    fn default() -> Self {
        Self {
            allow: Vec::new(),
            request: Vec::new(),
            deny: Vec::new(),
            input: InputMode::OwnPanes,
            command_line: CommandLineAccess::Deny,
            pane_limit: 32,
            confirm_timeout: 30_000,
            warning: true,
        }
    }
}
