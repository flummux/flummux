//! A command in a person's words, for the confirmation prompt.

use std::path::Path;
use std::time::Duration;

use super::State;
use crate::command::{
    Axis, BufferPin, CaptureRange, Choice, Command, CommandKind, CommandTarget, Direction,
    LayoutChoice, LineBound, MessageOverrides, Named, PaneScope, PaneTarget, QuestionText, WaitFor,
    WindowScope, WindowTarget,
};
use crate::copy::CopySearch;
use crate::model::{Pane, PaneId, WindowId, caret_letter};
use crate::pty::ProcessProbe;
use crate::session_options::turns_on_destroy_unattached;
use flummux_protocol::{DEFAULT_HIGHLIGHT_MS, ReportedState, Size};

/// The buffer a paste buffer command that names none uses.
const NEWEST_BUFFER: &str = "the newest automatic buffer";

/// What a zoom that names no pane is said to do. It names no direction: the
/// window may be zoomed or unzoomed by someone else before the person
/// answers, and the command toggles whatever it finds.
const TOGGLES_ZOOM: &str = ": zooms its active pane, or unzooms it if it is zoomed";

impl State {
    /// Each of `commands`, which run in this order, in one line
    /// ([`State::describe`]). `asks` are the kinds the policy asked about.
    /// The command that takes the last client off a session that then ends
    /// ([`State::ends_by_leaving`]) says that it ends, whether or not the
    /// policy asked about that.
    pub(crate) fn describe_all(&self, commands: &[Command], asks: &[CommandKind]) -> Vec<String> {
        let line = |(at, cmd): (usize, &Command)| {
            let mut named = asks.to_vec();
            if self.ends_by_leaving(cmd, &commands[..at]) {
                named.push(CommandKind::KillSession);
            }
            self.describe(cmd, &named)
        };
        commands.iter().enumerate().map(line).collect()
    }

    /// `cmd` in one line of one shape, `{tool} {target}{detail}{also}`, for
    /// a person to judge: every argument the command carries that changes
    /// what it does is shown. `asks` are the kinds the line names when they
    /// go beyond `cmd`'s own. Text from outside flummux is shown whole, never
    /// cut, since `y` grants all of it; it is made one line by [`escaped`],
    /// so it cannot start a line of its own or end its quote, and other
    /// hidden characters are left for the box to mark.
    pub(crate) fn describe(&self, cmd: &Command, asks: &[CommandKind]) -> String {
        let kind = cmd.kind();
        let mut line = tool(cmd);
        line.push_str(&self.target_text(cmd));
        line.push_str(&self.detail(cmd));
        let mut extras = effects(cmd);
        for ask in asks.iter().filter(|ask| **ask != kind) {
            let extra = also(cmd, *ask);
            if !extras.contains(&extra) {
                extras.push(extra);
            }
        }
        line.extend(extras);
        line.extend(empties(cmd));
        line
    }

    /// ` {target}` in display form, with a pane's foreground command or a
    /// session's or window's name; empty for a command with no target, and
    /// for a message or the pane numbers, whose client is only where they
    /// show.
    fn target_text(&self, cmd: &Command) -> String {
        if matches!(
            cmd,
            Command::DisplayMessage { .. }
                | Command::DisplayPanes { .. }
                | Command::ChooseTree { .. }
        ) {
            return String::new();
        }
        match cmd.target() {
            None => String::new(),
            Some(CommandTarget::Pane(id)) => format!(" {}", self.pane_text(id)),
            Some(CommandTarget::Window(id)) => format!(" {}", self.window_text(id)),
            Some(target @ CommandTarget::Session(id)) => {
                let name = self.sessions.get(&id).map(|session| session.name.as_str());
                format!(" {}", named(target, name))
            }
            Some(target @ CommandTarget::Client(_)) => format!(" {target}"),
        }
    }

    /// `%{id}`, then ` ({command})` when its foreground command is known.
    fn pane_text(&self, id: PaneId) -> String {
        let target = CommandTarget::Pane(id);
        let running = self
            .pane(id)
            .and_then(|pane| pane.handle.probe.as_deref())
            .and_then(ProcessProbe::command);
        match running {
            Some(command) => format!("{target} ({})", escaped(&command)),
            None => target.to_string(),
        }
    }

    /// `@{id}`, then ` "{name}"` when the window exists.
    fn window_text(&self, id: WindowId) -> String {
        let name = self
            .window_in_session(id)
            .map(|(_, window)| window.name.as_str());
        named(CommandTarget::Window(id), name)
    }

    /// What the command carries that a person judges it by.
    fn detail(&self, cmd: &Command) -> String {
        match cmd {
            Command::NewSession {
                name,
                command,
                cwd,
                size,
            } => {
                let name = name.as_deref().map(|name| format!(" {}", quoted(name)));
                let spawned = spawn(command.as_deref(), cwd.path());
                format!(
                    "{} {}{spawned}",
                    name.unwrap_or_default(),
                    dimensions(*size)
                )
            }
            Command::AttachClient { session, .. } => {
                format!(" to {}", quoted(&session.to_string()))
            }
            Command::ResizeClient { size, .. } => format!(" to {}", dimensions(*size)),
            Command::SendInput { bytes, .. } => {
                format!(": {}", quoted(&String::from_utf8_lossy(bytes)))
            }
            Command::SplitPane {
                axis, command, cwd, ..
            } => {
                let spawned = spawn(command.as_deref(), cwd.as_deref());
                format!(" with a new pane {}{spawned}", side(*axis).0)
            }
            Command::RespawnPane {
                pane,
                kill,
                command,
                cwd,
            } => {
                let stops = *kill && self.pane(*pane).is_some_and(Pane::runs);
                respawned(stops, command.as_deref(), cwd.as_deref())
            }
            Command::SelectWindow { target, .. } => format!(" to {}", self.window_choice(*target)),
            Command::SelectPane { origin, target, .. } => {
                format!(" to {}", self.pane_choice(*origin, *target))
            }
            Command::ZoomPane { pane, .. } => self.zoom_detail(*pane),
            Command::PasteBuffer {
                name,
                delete,
                bracket,
                separator,
                raw,
                shown,
                ..
            } => {
                let name = name.as_deref();
                let text = shown.as_deref().unwrap_or_else(|| self.held_text(name));
                pasting(name, text, *delete, *bracket, separator, *raw)
            }
            Command::SetBuffer {
                name,
                text,
                append: true,
                clipboard: Some(_),
                shown,
                ..
            } => {
                let name = name.as_deref();
                let held = shown.as_deref().unwrap_or_else(|| self.held_text(name));
                format!(
                    " {}: appends {}, and sets the clipboard to {}",
                    which_buffer(name),
                    quoted(text),
                    quoted(&format!("{held}{text}"))
                )
            }
            Command::JoinPane { beside, axis, .. } => {
                format!(" {} {}", side(*axis).1, self.pane_text(*beside))
            }
            Command::SwapPane { with, .. } => format!(" with {}", self.pane_text(*with)),
            _ => arguments(cmd).unwrap_or_else(|| self.named_text(cmd)),
        }
    }

    /// What a zoom on `pane`, or else the active pane, is said to do.
    fn zoom_detail(&self, pane: Option<PaneId>) -> String {
        pane.map_or_else(
            || TOGGLES_ZOOM.to_owned(),
            |pane| {
                format!(
                    ": zooms {}, or unzooms the window if it is zoomed",
                    self.pane_text(pane)
                )
            },
        )
    }

    /// What a rename (of a session, a window or a buffer), a message, a
    /// reload, a key table switch or an option carries: the text it sets,
    /// shows, reads or names.
    fn named_text(&self, cmd: &Command) -> String {
        match cmd {
            Command::RenameSession { name, .. } | Command::RenameWindow { name, .. } => {
                format!(" to {}", quoted(name))
            }
            Command::RenameBuffer {
                name,
                new_name,
                pin,
            } => self.buffer_rename(name.as_deref(), new_name, *pin),
            Command::DisplayMessage {
                text, overrides, ..
            } => format!("{}: {}", message_flags(overrides), quoted(text.source())),
            Command::ChooseTree { options, .. } => options
                .template
                .as_ref()
                .map(|template| format!(": runs {}", quoted(template.source())))
                .unwrap_or_default(),
            Command::SourceFile { path, .. } => self.reload_path(path.as_deref()),
            Command::SwitchClient { table, .. } => format!(" to key table {}", quoted(table)),
            Command::PromptUser(asks) => question(asks),
            Command::SetOption { name, value, .. } => match value {
                Some(value) => format!(": sets {} to {}", quoted(name), quoted(value)),
                None => format!(": unsets {}", quoted(name)),
            },
            _ => String::new(),
        }
    }

    /// The buffer a rename of `name` to `new_name` uses and the name it
    /// gives it, and that it replaces the buffer called `new_name` when that
    /// is another buffer than the one renamed. For a rename a person is asked
    /// about, the two buffers are those its `pin` recorded when they were
    /// asked, the only ones it can act on if it runs; for any other, those the
    /// names find now.
    fn buffer_rename(
        &self,
        name: Option<&str>,
        new_name: &str,
        pin: Option<[BufferPin; 2]>,
    ) -> String {
        let [renamed, replaced] = match pin {
            Some([renamed, replaced]) => [renamed.0, replaced.0],
            None => [
                self.buffers.serial(name),
                self.buffers.serial(Some(new_name)),
            ],
        };
        let other = replaced.filter(|serial| Some(*serial) != renamed);
        let clause = match other {
            Some(_) => format!(
                ", and replaces the buffer already called {}",
                quoted(new_name)
            ),
            None => String::new(),
        };
        format!(
            " {}: renames it to {}{clause}",
            which_buffer(name),
            quoted(new_name)
        )
    }

    /// The window a selection of `target` picks, in words.
    fn window_choice(&self, target: WindowTarget) -> String {
        match target {
            WindowTarget::Id(id) => self.window_text(id),
            WindowTarget::Index(index) => format!("window {index}"),
            WindowTarget::Next => "the next window".to_owned(),
            WindowTarget::Previous => "the previous window".to_owned(),
            WindowTarget::Last => "the last window used".to_owned(),
        }
    }

    /// The pane a selection of `target` from `origin` picks, in words.
    fn pane_choice(&self, origin: Option<PaneId>, target: PaneTarget) -> String {
        let from = || origin.map_or_else(|| "the active pane".to_owned(), |o| self.pane_text(o));
        match target {
            PaneTarget::Id(id) => self.pane_text(id),
            PaneTarget::Towards(direction) => {
                format!("the pane {} {}", way(direction).1, from())
            }
            PaneTarget::Next => format!("the pane after {}", from()),
            PaneTarget::Previous => format!("the pane before {}", from()),
            PaneTarget::Last => "the last pane used".to_owned(),
        }
    }

    /// ` "{path}"`, the file a reload of `path` would read, in full; every
    /// file it may read, joined by ` or `, when it searches for one. A path
    /// that names no file is shown as given.
    fn reload_path(&self, path: Option<&Path>) -> String {
        let shown = |path: &Path| quoted(&path.to_string_lossy());
        let read: Vec<String> = match (self.reload.resolve(path), path) {
            (Ok(source), _) => source.paths().iter().map(|path| shown(path)).collect(),
            (Err(_), Some(path)) => vec![shown(path)],
            (Err(_), None) => return String::new(),
        };
        format!(" {}", read.join(" or "))
    }
}

/// ` "{text}"` of the question `asks`, then its title, what may be chosen and
/// whether an answer may be typed.
fn question(asks: &QuestionText) -> String {
    let title = asks.title.as_ref();
    let title = title.map(|title| format!(", titled {}", quoted(title)));
    let option = |option: &Choice| match &option.description {
        Some(description) => format!("{} ({})", quoted(&option.label), quoted(description)),
        None => quoted(&option.label),
    };
    let options: Vec<String> = asks.options.iter().map(option).collect();
    let several = if asks.multiple { "several " } else { "" };
    let choice =
        (!options.is_empty()).then(|| format!(", to choose {several}from {}", options.join(", ")));
    let typed = asks.allow_text || options.is_empty();
    let typed = typed.then(|| ", taking a typed answer".to_owned());
    let more: String = [title, choice, typed].into_iter().flatten().collect();
    format!(" {}{more}", quoted(&asks.text))
}

/// The `display-message` flags that give a message `overrides`, each after a
/// space.
fn message_flags(overrides: &MessageOverrides) -> String {
    let kind = overrides.kind.map(|kind| format!(" -T {}", kind.name()));
    let position = overrides
        .position
        .map(|position| format!(" -P {}", position.name()));
    let lasts = overrides
        .lasts
        .map(|time| format!(" -d {}", time.unwrap_or_default().as_millis()));
    [kind, position, lasts].into_iter().flatten().collect()
}

/// What `cmd` carries, in words, for a command whose detail needs nothing of
/// the state; `None` for any other.
fn arguments(cmd: &Command) -> Option<String> {
    let text = match cmd {
        Command::NewWindow {
            index,
            command,
            cwd,
            ..
        } => placed(*index, &spawn(command.as_deref(), cwd.as_deref())),
        Command::ResizePane {
            direction, cells, ..
        } => format!(
            ": {} {}",
            count(u64::from(*cells), "cell"),
            way(*direction).0
        ),
        Command::BreakPane {
            to: Some(session), ..
        } => format!(" into a new window of {}", CommandTarget::Session(*session)),
        Command::ScrollPane { lines, .. } => {
            let way = if *lines < 0 { "down" } else { "up" };
            format!(": {} {way}", count(u64::from(lines.unsigned_abs()), "line"))
        }
        Command::ListWindows {
            scope: WindowScope::All,
        }
        | Command::ListPanes {
            scope: PaneScope::All,
            ..
        } => " of every session".to_owned(),
        Command::SelectLayout { choice, .. } => format!(": {}", layout_choice(*choice)),
        Command::RotateWindow { down, .. } => {
            format!(
                ": each pane one place {}",
                if *down { "down" } else { "up" }
            )
        }
        Command::CapturePane { range, escapes, .. } => captured(*range, *escapes),
        Command::WaitPane { until, .. } => waiting(until),
        Command::HighlightPane { duration_ms, .. } => highlighted(*duration_ms),
        Command::ReportState { state } => match state {
            ReportedState::Working => ": working",
            ReportedState::Waiting => ": waiting",
            ReportedState::Idle => ": idle",
        }
        .to_owned(),
        Command::EnterCopyMode {
            page_up,
            exit_at_bottom,
            ..
        } => {
            let up = if *page_up { " -u" } else { "" };
            let exit = if *exit_at_bottom { " -e" } else { "" };
            format!(": copy-mode{up}{exit}")
        }
        Command::CopyModeAction { action, count, .. } => {
            format!(": send-keys -X {}{}", action.name(), repeat_flag(*count))
        }
        Command::CopyModeSearch { search, count, .. } => {
            let text = match search {
                CopySearch::New { text, .. } => format!(" {:?}", text.as_str()),
                CopySearch::Again | CopySearch::Reverse => String::new(),
            };
            format!(
                ": send-keys -X {}{text}{}",
                search.name(),
                repeat_flag(*count)
            )
        }
        Command::CopyModeAt { col, row, then, .. } => match then.action() {
            None => format!(": copy-mode cursor to column {col}, row {row}"),
            Some(action) => format!(
                ": send-keys -X {} at column {col}, row {row}",
                action.name()
            ),
        },
        _ => return buffer_detail(cmd),
    };
    Some(text)
}

/// The index a new window is asked to take, if one is, then what it runs,
/// `spawned`.
fn placed(index: Option<u32>, spawned: &str) -> String {
    let place = index.map(|index| format!(" at index {index}"));
    format!("{}{spawned}", place.unwrap_or_default())
}

/// The `-N` flag of a copy-mode command run `count` times; nothing for
/// once.
fn repeat_flag(count: u32) -> String {
    if count > 1 {
        format!(" -N {count}")
    } else {
        String::new()
    }
}

/// What a set or delete of a paste buffer carries, in words: the
/// buffer it uses and the text it writes; `None` for any other command.
fn buffer_detail(cmd: &Command) -> Option<String> {
    let which = |name: &Option<String>| which_buffer(name.as_deref());
    let text = match cmd {
        Command::SetBuffer {
            name,
            text,
            append,
            clipboard,
            ..
        } => {
            let set = match (name, append) {
                (_, true) => format!(" {}: appends {}", which(name), quoted(text)),
                (Some(name), false) => format!(" {} to {}", quoted(name), quoted(text)),
                (None, false) => format!(" a new automatic buffer to {}", quoted(text)),
            };
            let copies = if clipboard.is_some() {
                ", and sets the clipboard"
            } else {
                ""
            };
            format!("{set}{copies}")
        }
        Command::DeleteBuffer { name, .. } => format!(" {}", which(name)),
        _ => return None,
    };
    Some(text)
}

/// `: {buffer}, holding {text}` for a paste of the buffer `name` that types
/// `text`, then whether it types control characters as they are, how it
/// types each newline, whether it brackets the paste and whether it deletes
/// the buffer.
fn pasting(
    name: Option<&str>,
    text: &str,
    delete: bool,
    bracket: bool,
    separator: &str,
    raw: bool,
) -> String {
    let held = if text.is_empty() {
        "nothing".to_owned()
    } else {
        quoted(text)
    };
    let controls = if raw {
        ", its control characters typed as they are"
    } else {
        ""
    };
    let bracketed = if bracket {
        ", bracketed if the program asks"
    } else {
        ""
    };
    let deletes = if delete { ", then deletes it" } else { "" };
    format!(
        ": {}, holding {held}{controls}, each newline as {}{bracketed}{deletes}",
        which_buffer(name),
        quoted(separator)
    )
}

/// The buffer `name`, quoted, or with no name the newest automatic one.
fn which_buffer(name: Option<&str>) -> String {
    name.map_or_else(|| NEWEST_BUFFER.to_owned(), quoted)
}

/// What `cmd` does beyond its own kind that its line names whether or not
/// the policy asked about it: moving focus, a join's unzooming, and a
/// session that ends once nothing shows it.
fn effects(cmd: &Command) -> Vec<String> {
    let mut kinds = Vec::new();
    if !cmd.focus_kinds().is_empty() {
        kinds.push(CommandKind::SelectPane);
    }
    if matches!(cmd, Command::JoinPane { .. }) {
        kinds.push(CommandKind::ZoomPane);
    }
    if let Command::SetOption { name, value, .. } = cmd
        && turns_on_destroy_unattached(name, value.as_deref())
    {
        kinds.push(CommandKind::KillSession);
    }
    kinds.into_iter().map(|kind| also(cmd, kind)).collect()
}

/// What `cmd` ends besides when the pane it takes out of its window is the
/// last there, or the window it closes is its session's last; `None` for a
/// command that empties neither. A window whose only pane `break-pane` names
/// moves rather than closes, and its session can end only if it goes to
/// another. It is said as a condition, not as what the layout shows now: a
/// pane may close, or be moved, before the person answers.
fn empties(cmd: &Command) -> Option<String> {
    match cmd {
        Command::JoinPane { pane, .. } | Command::KillPane { pane } => Some(format!(
            "; if {} is its window's only pane, that window closes, and if that was \
             its session's last window, the session ends and its clients are detached",
            CommandTarget::Pane(*pane)
        )),
        Command::BreakPane { pane, to, .. } => Some(format!(
            "; if {} is its window's only pane, that window moves instead{}",
            CommandTarget::Pane(*pane),
            if to.is_some() {
                ", and if its session is left with no window, the session ends \
                 and its clients are detached"
            } else {
                ""
            }
        )),
        Command::KillWindow { window } => Some(format!(
            "; if {} is its session's only window, the session ends and its clients \
             are detached",
            CommandTarget::Window(*window)
        )),
        _ => None,
    }
}

/// The layout a `select-layout` of `choice` applies, in words.
fn layout_choice(choice: LayoutChoice) -> String {
    match choice {
        LayoutChoice::Preset(preset) => preset.name().to_owned(),
        LayoutChoice::Next => "the next layout".to_owned(),
        LayoutChoice::Previous => "the previous layout".to_owned(),
        LayoutChoice::Reapply => "its last layout again".to_owned(),
    }
}

/// `{cols}x{rows}`.
fn dimensions(size: Size) -> String {
    format!("{}x{}", size.cols, size.rows)
}

/// Where a pane put along `axis` lies: on its own (`below`), and as a phrase
/// that goes before the pane it lies beside (`to the right of`).
fn side(axis: Axis) -> (&'static str, &'static str) {
    match axis {
        Axis::LeftRight => ("to the right", "to the right of"),
        Axis::TopBottom => ("below", "below"),
    }
}

/// `direction` in words: as a way to move (`left`), and as where a pane
/// that way of another lies (`left of`).
fn way(direction: Direction) -> (&'static str, &'static str) {
    match direction {
        Direction::Up => ("up", "above"),
        Direction::Down => ("down", "below"),
        Direction::Left => ("left", "left of"),
        Direction::Right => ("right", "right of"),
    }
}

/// `{n} {unit}`, with an `s` unless `n` is 1.
fn count(n: u64, unit: &str) -> String {
    if n == 1 {
        format!("1 {unit}")
    } else {
        format!("{n} {unit}s")
    }
}

/// `: from {start} to {end}` for a capture of `range`, then `, with styles`
/// when it keeps them.
fn captured(range: CaptureRange, escapes: bool) -> String {
    let bound = |bound: LineBound, edge: &str| match bound {
        LineBound::At(line) => format!("line {line}"),
        LineBound::Edge => edge.to_owned(),
    };
    let start = bound(range.start, "the oldest line");
    let end = bound(range.end, "the last row");
    let styles = if escapes { ", with styles" } else { "" };
    format!(": from {start} to {end}{styles}")
}

/// `: ` and what a wait for `until` reads and what ends it: the cursor it
/// reads from, its pattern, its quiet time, the command's exit and its
/// timeout, in that order.
fn waiting(until: &WaitFor) -> String {
    let mut ends = Vec::new();
    if let Some(after) = until.after {
        ends.push(format!("from byte {after} of its output"));
    }
    if let Some(pattern) = &until.pattern {
        ends.push(format!("for {}", quoted(pattern.source())));
    }
    if let Some(quiet) = until.quiet {
        ends.push(format!("quiet {} s", seconds(quiet)));
    }
    if until.until_exit {
        ends.push("until its command exits".to_owned());
    }
    ends.push(format!("at most {} s", seconds(until.timeout)));
    format!(": {}", ends.join(", "))
}

/// `: for {n} s` for a highlight of `duration_ms`, or of the default time.
fn highlighted(duration_ms: Option<u32>) -> String {
    let ms = duration_ms.unwrap_or(DEFAULT_HIGHLIGHT_MS);
    format!(": for {} s", seconds(Duration::from_millis(u64::from(ms))))
}

/// `time` in seconds, as a decimal with no trailing zeros.
fn seconds(time: Duration) -> String {
    time.as_secs_f64().to_string()
}

/// The tmux command name of `cmd`; the name of its kind for a command that
/// has no tmux name of its own.
fn tool(cmd: &Command) -> String {
    let kind = cmd.kind();
    let name = match kind {
        CommandKind::NewSession => "new-session",
        CommandKind::AttachClient => "attach-client",
        CommandKind::DetachClient => "detach-client",
        CommandKind::ResizeClient => "resize-client",
        CommandKind::SendInput => match cmd {
            Command::PasteBuffer { .. } => "paste-buffer",
            _ => "send-keys",
        },
        CommandKind::SplitPane => "split-window",
        CommandKind::NewWindow => "new-window",
        CommandKind::SelectPane => "select-pane",
        CommandKind::SelectWindow => "select-window",
        CommandKind::ResizePane => "resize-pane",
        CommandKind::ZoomPane => "zoom-pane",
        CommandKind::KillPane => "kill-pane",
        CommandKind::BreakPane => "break-pane",
        CommandKind::JoinPane => "join-pane",
        CommandKind::ScrollPane => "scroll-pane",
        CommandKind::DisplayMessage => match cmd {
            Command::DisplayPanes { .. } => "display-panes",
            Command::ChooseTree { .. } => "choose-tree",
            _ => "display-message",
        },
        CommandKind::SourceFile => "source-file",
        CommandKind::KillSession => "kill-session",
        CommandKind::KillWindow => "kill-window",
        CommandKind::RenameSession => "rename-session",
        CommandKind::RenameWindow => "rename-window",
        CommandKind::KillServer => "kill-server",
        CommandKind::SwitchClient => "switch-client",
        CommandKind::WindowLayout => match cmd {
            Command::RotateWindow { .. } => "rotate-window",
            _ => "select-layout",
        },
        CommandKind::SwapPane => "swap-pane",
        CommandKind::RespawnPane => "respawn-pane",
        CommandKind::HighlightPane => "highlight-pane",
        CommandKind::SetOption => "set-option",
        CommandKind::PromptUser => "prompt-user",
        CommandKind::AgentActivity => "list-agent-activity",
        CommandKind::ReportState => "report-state",
        CommandKind::ServerList => match cmd {
            Command::ListSessions => "list-sessions",
            Command::ListWindows { .. } => "list-windows",
            Command::ListPanes { .. } => "list-panes",
            Command::HasSession { .. } => "has-session",
            _ => return kind.to_string(),
        },
        CommandKind::CapturePane => match cmd {
            Command::CapturePane { .. } => "capture-pane",
            Command::WaitPane { .. } => "wait-for-output",
            _ => return kind.to_string(),
        },
        CommandKind::BufferWrite => match cmd {
            Command::DeleteBuffer { .. } => "delete-buffer",
            Command::RenameBuffer { .. } => "rename-buffer",
            _ => "set-buffer",
        },
        CommandKind::BufferRead => "list-buffers",
        CommandKind::ClientClipboard => return kind.to_string(),
    };
    name.to_owned()
}

/// `{target}`, then ` "{name}"` when the object was found.
fn named(target: CommandTarget, name: Option<&str>) -> String {
    match name {
        Some(name) => format!("{target} {}", quoted(name)),
        None => target.to_string(),
    }
}

/// `: runs "{arg}" "{arg}"…` for a spawn's `argv`, each argument quoted on
/// its own so their bounds show, then ` in "{cwd}"` when it was given.
fn spawn(argv: Option<&[String]>, cwd: Option<&Path>) -> String {
    let mut line = String::new();
    if let Some(argv) = argv {
        line.push_str(": runs");
        for arg in argv {
            line.push(' ');
            line.push_str(&quoted(arg));
        }
    }
    if let Some(cwd) = cwd {
        line.push_str(" in ");
        line.push_str(&quoted(&cwd.to_string_lossy()));
    }
    line
}

/// What a respawn runs, where, and whether it stops a running program
/// first.
fn respawned(stops: bool, argv: Option<&[String]>, cwd: Option<&Path>) -> String {
    let mut line = match argv {
        Some(argv) => spawn(Some(argv), cwd),
        None => format!(": runs its last command again{}", spawn(None, cwd)),
    };
    if stops {
        line.push_str(", stopping the program running there first");
    }
    line
}

/// What `ask` adds to `cmd` when `cmd` is not itself of that kind. A join
/// unzooms the windows of both panes it names, not one, and says so as a
/// condition: either window may be zoomed or unzoomed before the person
/// answers.
fn also(cmd: &Command, ask: CommandKind) -> String {
    match (ask, cmd) {
        (CommandKind::SelectPane | CommandKind::SelectWindow, _) => {
            ", and moves your focus".to_owned()
        }
        (CommandKind::ZoomPane, Command::JoinPane { .. }) => {
            ", and unzooms the window of each pane if it is zoomed".to_owned()
        }
        (CommandKind::ZoomPane, _) => ", and unzooms its window".to_owned(),
        (CommandKind::KillSession, Command::SetOption { .. }) => {
            ", and ends the session once no client shows it".to_owned()
        }
        (CommandKind::KillSession, Command::DetachClient { .. }) => {
            ", and ends its session if no other client shows it".to_owned()
        }
        (CommandKind::KillSession, Command::AttachClient { .. }) => {
            ", and ends the session it leaves if no other client shows it".to_owned()
        }
        (other, _) => format!(", and needs {other}"),
    }
}

/// `text` [`escaped`], in quotes.
pub(super) fn quoted(text: &str) -> String {
    format!("\"{}\"", escaped(text))
}

/// `text` on one line that cannot end a quote: each C0 control and DEL in
/// caret notation (`^J` for a newline, `^[` for escape, `^?` for DEL), and
/// `"` and `\` behind a `\`.
fn escaped(text: &str) -> String {
    text.chars().fold(String::new(), |mut line, ch| {
        if let Some(letter) = caret_letter(ch) {
            line.extend(['^', letter]);
        } else {
            if matches!(ch, '"' | '\\') {
                line.push('\\');
            }
            line.push(ch);
        }
        line
    })
}

#[cfg(test)]
mod tests;
