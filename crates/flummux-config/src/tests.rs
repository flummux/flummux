use std::error::Error as _;
use std::path::{Path, PathBuf};

use crate::load::read_regular_file;
use crate::{
    Agents, BindingSpec, BorderLines, BoxPosition, CommandLineAccess, Config, ConfigError,
    ConfigFile, ConfigSource, FileError, InputMode, MessageOptions, MessageType, ModeKeys, Options,
    PulseEffect, RemainOnExit, RippleDirection, SetClipboard, Status, StatusPosition, Table, load,
    parse,
};
use crate::{
    BellAction, NotificationOptions, NotificationTerminal, NotificationWhen, VisualBell, WindowSize,
};

#[test]
fn empty_file_is_the_defaults() {
    let config = parse("").expect("empty parses");
    assert_eq!(config, Config::default());
    assert_eq!(config.options.prefix, "C-b");
    assert_eq!(config.options.repeat_time, 500);
    assert_eq!(config.options.escape_time, 10);
    assert_eq!(config.options.history_limit, 2000);
    assert_eq!(config.options.pane_active_border_style, "fg=green");
    assert_eq!(config.options.pane_border_lines, BorderLines::Single);
    assert_eq!(
        config.options.pane_highlight_pulse,
        [
            PulseEffect::Colour,
            PulseEffect::Brightness,
            PulseEffect::Ripple
        ]
    );
    assert_eq!(config.options.highlight_pane_colour, "magenta");
}

#[test]
fn ripple_is_a_pulse_effect() {
    let o = parse("[options]\npane-highlight-pulse = [\"ripple\"]")
        .expect("parses")
        .options;
    assert_eq!(o.pane_highlight_pulse, [PulseEffect::Ripple]);
    let err = parse("[options]\npane-highlight-pulse = [\"ripples\"]").expect_err("rejected");
    assert!(err.to_string().contains("ripple"), "{err}");
}

#[test]
fn ripple_options_default_and_parse() {
    let d = Config::default().options;
    assert_eq!((d.highlight_ripple_depth, d.highlight_ripple_width), (4, 2));
    let o = parse("[options]\nhighlight-ripple-depth = 9\nhighlight-ripple-width = 3")
        .expect("parses")
        .options;
    assert_eq!((o.highlight_ripple_depth, o.highlight_ripple_width), (9, 3));
    assert!(parse("[options]\nhighlight-ripple-depth = -1").is_err());
}

#[test]
fn ripple_direction_parses() {
    let d = Config::default().options;
    assert_eq!(d.highlight_ripple_direction, RippleDirection::In);
    for (value, want) in [
        ("in", RippleDirection::In),
        ("out", RippleDirection::Out),
        ("both", RippleDirection::Both),
    ] {
        let o = parse(&format!(
            "[options]\nhighlight-ripple-direction = \"{value}\""
        ))
        .expect("parses")
        .options;
        assert_eq!(o.highlight_ripple_direction, want, "{value}");
    }
    let err = parse("[options]\nhighlight-ripple-direction = \"sideways\"").expect_err("rejected");
    let ConfigError::Syntax(message) = err else {
        panic!("expected Syntax, got {err:?}");
    };
    assert!(message.contains("highlight-ripple-direction"), "{message}");
}

#[test]
fn naming_options_default_as_tmux_does() {
    let o = parse("").expect("parses").options;
    assert!(o.automatic_rename && !o.allow_rename && !o.set_titles);
    assert_eq!(
        o.set_titles_string,
        "#{session_name}:#{window_index}:#{window_name} - \"#{pane_title}\""
    );
    let set = parse(
        "[options]\nautomatic-rename = false\nallow-rename = true\nset-titles = true\nset-titles-string = \"#{window_name}\"",
    )
    .expect("parses")
    .options;
    assert!(!set.automatic_rename && set.allow_rename && set.set_titles);
    assert_eq!(set.set_titles_string, "#{window_name}");
}

#[test]
fn set_option_overrides_only_itself() {
    let config = parse("[options]\nrepeat-time = 0").expect("parses");
    assert_eq!(config.options.repeat_time, 0);
    assert_eq!(config.options.prefix, "C-b");
}

/// Asserts that `[options] option` parses each of `words` into the value
/// `read` takes from the options, and that another word or a boolean is an
/// error naming the option.
fn assert_parses_words<T: PartialEq + std::fmt::Debug>(
    option: &str,
    words: &[(&str, T)],
    read: fn(&Options) -> T,
) {
    for (word, value) in words {
        let config = parse(&format!("[options]\n{option} = \"{word}\""));
        assert_eq!(read(&config.expect(word).options), *value, "{word}");
    }
    for bad in ["\"never\"", "true"] {
        let err = parse(&format!("[options]\n{option} = {bad}")).expect_err(bad);
        assert!(err.to_string().contains(option), "{err}");
    }
}

#[test]
fn remain_on_exit_parses_its_words() {
    assert_eq!(Options::default().remain_on_exit, RemainOnExit::Off);
    let words = [
        ("off", RemainOnExit::Off),
        ("on", RemainOnExit::On),
        ("failed", RemainOnExit::Failed),
        ("key", RemainOnExit::Key),
        ("failed-key", RemainOnExit::FailedKey),
    ];
    assert_parses_words("remain-on-exit", &words, |options| options.remain_on_exit);
}

#[test]
fn bell_options_parse_their_words() {
    let defaults = Options::default();
    assert_eq!(defaults.bell_action, BellAction::Any);
    assert_eq!(defaults.visual_bell, VisualBell::Off);
    let actions = [
        ("any", BellAction::Any),
        ("none", BellAction::Ignored),
        ("current", BellAction::Current),
        ("other", BellAction::Other),
    ];
    assert_parses_words("bell-action", &actions, |options| options.bell_action);
    let visuals = [
        ("off", VisualBell::Off),
        ("on", VisualBell::On),
        ("both", VisualBell::Both),
    ];
    assert_parses_words("visual-bell", &visuals, |options| options.visual_bell);
}

const POSITIONS: [(&str, BoxPosition); 7] = [
    ("top-left", BoxPosition::TopLeft),
    ("top", BoxPosition::Top),
    ("top-right", BoxPosition::TopRight),
    ("center", BoxPosition::Center),
    ("bottom-left", BoxPosition::BottomLeft),
    ("bottom", BoxPosition::Bottom),
    ("bottom-right", BoxPosition::BottomRight),
];

#[test]
fn prompt_position_defaults_to_the_center_and_takes_seven_names() {
    assert_eq!(Options::default().prompt.position, BoxPosition::Center);
    assert!(Options::default().prompt.close_question_in_view);
    let kept = parse("[options.prompt]\nclose-question-in-view = false").expect("parses");
    assert!(!kept.options.prompt.close_question_in_view);
    let empty = parse("[options.prompt]").expect("parses").options;
    assert!(empty.prompt.close_question_in_view);
    assert_eq!(empty.prompt.position, BoxPosition::Center);
    assert_parses_words("prompt.position", &POSITIONS, |options| {
        options.prompt.position
    });
}

#[test]
fn message_options_default_to_a_top_right_box_for_750_ms() {
    let defaults = MessageOptions {
        kind: MessageType::Box,
        position: BoxPosition::TopRight,
        display_time: 750,
    };
    assert_eq!(Options::default().message, defaults);
    let empty = parse("[options.message]").expect("parses").options;
    assert_eq!(empty.message, defaults);
}

#[test]
fn message_options_parse() {
    let types = [("box", MessageType::Box), ("line", MessageType::Line)];
    assert_parses_words("message.type", &types, |options| options.message.kind);
    assert_parses_words("message.position", &POSITIONS, |options| {
        options.message.position
    });
    let set = parse("[options.message]\ndisplay-time = 0").expect("parses");
    assert_eq!(set.options.message.display_time, 0);
}

#[test]
fn an_unknown_message_option_is_an_error() {
    let err = parse("[options.message]\nplace = \"top\"").expect_err("rejected");
    let message = err.to_string();
    assert!(message.contains("unknown field `place`"), "{message}");
}

#[test]
fn display_time_outside_the_message_table_is_refused_by_name() {
    let err = parse("[options]\ndisplay-time = 750").expect_err("rejected");
    let message = err.to_string();
    assert!(
        message.contains("unknown field `display-time`"),
        "{message}"
    );
}

#[test]
fn notifications_ring_the_bell_alone_by_default() {
    let defaults = NotificationOptions {
        terminal: NotificationTerminal::Off,
        command: Vec::new(),
        bell: true,
        when: NotificationWhen::Unfocused,
        allow_programs: false,
    };
    assert_eq!(Options::default().notifications, defaults);
    let empty = parse("[options.notifications]").expect("parses").options;
    assert_eq!(empty.notifications, defaults);
}

#[test]
fn notification_options_parse() {
    let terminals = [
        ("off", NotificationTerminal::Off),
        ("osc9", NotificationTerminal::Osc9),
        ("osc99", NotificationTerminal::Osc99),
        ("osc777", NotificationTerminal::Osc777),
    ];
    assert_parses_words("notifications.terminal", &terminals, |options| {
        options.notifications.terminal
    });
    let whens = [
        ("unfocused", NotificationWhen::Unfocused),
        ("always", NotificationWhen::Always),
    ];
    assert_parses_words("notifications.when", &whens, |options| {
        options.notifications.when
    });
    let set = "[options.notifications]\ncommand = [\"notify-send\", \"-u\"]\nbell = false";
    let set = parse(set).expect("parses").options.notifications;
    assert_eq!(set.command, ["notify-send", "-u"]);
    assert!(!set.bell);
    let allow = |value: &str| {
        let set = format!("[options.notifications]\nallow-programs = {value}");
        parse(&set).map(|config| config.options.notifications.allow_programs)
    };
    assert!(allow("true").expect("parses"));
    assert!(allow("\"on\"").is_err());
}

#[test]
fn an_unknown_notification_option_is_an_error() {
    let err = parse("[options.notifications]\nsound = true").expect_err("rejected");
    let message = err.to_string();
    assert!(message.contains("unknown field `sound`"), "{message}");
}

#[test]
fn an_unknown_prompt_option_is_an_error() {
    let err = parse("[options.prompt]\npostion = \"top\"").expect_err("rejected");
    assert!(err.to_string().contains("postion"), "{err}");
}

#[test]
fn sizing_options_parse() {
    let defaults = Options::default();
    assert_eq!(defaults.default_size, "80x24");
    assert_eq!(defaults.window_size, WindowSize::Smallest);
    assert!(defaults.aggressive_resize);
    let modes = [
        ("smallest", WindowSize::Smallest),
        ("largest", WindowSize::Largest),
        ("latest", WindowSize::Latest),
        ("manual", WindowSize::Manual),
    ];
    assert_parses_words("window-size", &modes, |options| options.window_size);
    let set = parse("[options]\ndefault-size = \"100x30\"\naggressive-resize = false")
        .expect("parses")
        .options;
    assert_eq!(set.default_size, "100x30");
    assert!(!set.aggressive_resize);
}

#[test]
fn unknown_option_is_a_syntax_error() {
    let err = parse("[options]\nprefx = \"C-a\"").expect_err("rejected");
    let ConfigError::Syntax(message) = err else {
        panic!("expected Syntax, got {err:?}");
    };
    assert!(message.contains("prefx"), "{message}");
    assert!(message.contains("line 2"), "{message}");
}

#[test]
fn unknown_table_is_an_error() {
    assert!(parse("[agent]\n").is_err());
}

#[test]
fn agents_table_defaults() {
    let agents = parse("").expect("parses").agents;
    assert!(agents.allow.is_empty() && agents.request.is_empty() && agents.deny.is_empty());
    assert_eq!(agents.input, InputMode::OwnPanes);
    assert!(agents.warning);
    assert_eq!(agents, Agents::default());

    let agents = parse("[agents]\ninput = \"confirm\"\nwarning = false")
        .expect("parses")
        .agents;
    assert_eq!(agents.input, InputMode::Confirm);
    assert!(!agents.warning);
}

#[test]
fn agents_pane_limit_defaults_to_32_and_parses() {
    assert_eq!(Agents::default().pane_limit, 32);
    let agents = parse("[agents]\npane-limit = 5").expect("parses").agents;
    assert_eq!(agents.pane_limit, 5);
}

#[test]
fn agents_command_line_is_denied_unless_allowed() {
    assert_eq!(Agents::default().command_line, CommandLineAccess::Deny);
    let parsed = |value: &str| parse(&format!("[agents]\ncommand-line = {value}"));
    let access = |value| parsed(value).expect("parses").agents.command_line;
    assert_eq!(access("\"allow\""), CommandLineAccess::Allow);
    assert_eq!(access("\"deny\""), CommandLineAccess::Deny);
    assert!(parsed("\"confirm\"").is_err());
    assert!(parsed("true").is_err());
}

#[test]
fn confirm_timeout_parses_in_milliseconds() {
    assert_eq!(Agents::default().confirm_timeout, 30_000);
    let agents = parse("[agents]\nconfirm-timeout = 45000")
        .expect("parses")
        .agents;
    assert_eq!(agents.confirm_timeout, 45_000);
}

#[test]
fn user_options_are_a_table_of_strings() {
    let config = parse("[user-options]\naccent = \"#1e1e2e\"").expect("parses");
    assert_eq!(config.user_options["accent"], "#1e1e2e");
    assert!(parse("").expect("parses").user_options.is_empty());
}

#[test]
fn a_user_option_must_be_a_string() {
    let err = parse("[user-options]\nx = 1").expect_err("rejected");
    assert!(err.to_string().contains("invalid type"), "{err}");
}

#[test]
fn buffer_options_default_to_tmux_and_parse() {
    let options = parse("").expect("parses").options;
    assert_eq!(options.set_clipboard, SetClipboard::External);
    assert_eq!(options.buffer_limit, 50);
    let options = parse("[options]\nset-clipboard = \"off\"\nbuffer-limit = 7")
        .expect("parses")
        .options;
    assert_eq!(options.set_clipboard, SetClipboard::Off);
    assert_eq!(options.buffer_limit, 7);
    let on = parse("[options]\nset-clipboard = \"on\"").expect("parses");
    assert_eq!(on.options.set_clipboard, SetClipboard::On);
}

#[test]
fn set_clipboard_names_its_values() {
    let err = parse("[options]\nset-clipboard = \"always\"").expect_err("rejected");
    let message = err.to_string();
    for value in ["`on`", "`external`", "`off`"] {
        assert!(message.contains(value), "{message}");
    }
}

#[test]
fn status_options_have_tmux_defaults() {
    let options = parse("").expect("parses").options;
    assert_eq!(options.status, Status::On);
    assert_eq!(options.status_position, StatusPosition::Bottom);
    assert_eq!(options.status_interval, 15);
    assert_eq!(options.status_style, "bg=green,fg=black");
    assert_eq!(options.status_left, "[#S] ");
    assert_eq!(options.status_left_length, 10);
    assert_eq!(
        options.status_right,
        "#{?pane_title,\"#{=21:pane_title}\" ,}%H:%M %d-%b-%y"
    );
    assert_eq!(options.status_right_length, 40);
    let window = "#{?window_highlight_flag,#[reverse],}#I:#W#{?window_flags,#{window_flags}, }";
    assert_eq!(options.window_status_format, window);
    assert_eq!(options.window_status_current_format, window);
    assert_eq!(options.window_status_separator, " ");
}

#[test]
fn status_takes_on_or_off() {
    let options = parse("[options]\nstatus = \"off\"")
        .expect("parses")
        .options;
    assert_eq!(options.status, Status::Off);
    for bad in ["status = true", "status = \"2\""] {
        let err = parse(&format!("[options]\n{bad}")).expect_err("rejected");
        assert!(err.to_string().contains("status"), "{err}");
    }
}

#[test]
fn status_position_takes_top_or_bottom() {
    let options = parse("[options]\nstatus-position = \"top\"")
        .expect("parses")
        .options;
    assert_eq!(options.status_position, StatusPosition::Top);
    assert!(parse("[options]\nstatus-position = \"left\"").is_err());
}

#[test]
fn old_dangerous_tables_are_rejected() {
    assert!(parse("[dangerous]\nallow = []").is_err());
    assert!(parse("[agents.danger]\nx = true").is_err());
}

/// Creates each named file with its text in a new directory, and returns the
/// directory and the source that searches `names` in order.
fn search(files: &[(&str, &str)], names: &[&str]) -> (tempfile::TempDir, ConfigSource) {
    let dir = tempfile::tempdir().expect("tempdir");
    for (name, text) in files {
        std::fs::write(dir.path().join(name), text).expect("write");
    }
    let paths = names.iter().map(|name| dir.path().join(name)).collect();
    (dir, ConfigSource::Search(paths))
}

const ONE: &str = "[options]\nbase-index = 1";
const TWO: &str = "[options]\nbase-index = 2";

/// The file `source` finds.
fn found(source: &ConfigSource) -> ConfigFile {
    load(source).expect("loads").expect("a file is found")
}

#[test]
fn the_first_file_found_is_used_alone() {
    let (dir, source) = search(
        &[("a", "[options]\nrepeat-time = 7"), ("b", ONE)],
        &["a", "b"],
    );
    let file = found(&source);
    assert_eq!(file.path, dir.path().join("a"));
    assert_eq!(file.config.options.repeat_time, 7);
    assert_eq!(file.config.options.base_index, 0, "nothing comes from b");
}

#[test]
fn a_missing_file_moves_on_to_the_next() {
    let (dir, source) = search(&[("b", ONE)], &["a", "b"]);
    let file = found(&source);
    assert_eq!(file.path, dir.path().join("b"));
    assert_eq!(file.config.options.base_index, 1);
}

#[test]
fn no_file_found_is_none() {
    let (_dir, source) = search(&[], &["a", "b"]);
    assert_eq!(load(&source).expect("not an error"), None);
}

#[test]
fn each_load_searches_afresh() {
    let (dir, source) = search(&[("b", ONE)], &["a", "b"]);
    assert_eq!(found(&source).path, dir.path().join("b"));
    std::fs::write(dir.path().join("a"), TWO).expect("write");
    let file = found(&source);
    assert_eq!(file.path, dir.path().join("a"));
    assert_eq!(file.config.options.base_index, 2);
}

#[test]
fn a_broken_file_ends_the_search() {
    let (dir, source) = search(&[("a", "[options"), ("b", ONE)], &["a", "b"]);
    let err = load(&source).expect_err("invalid");
    assert_eq!(err.path, dir.path().join("a"));
    assert!(matches!(err.error, ConfigError::Syntax(_)), "{err:?}");

    let (dir, source) = search(&[("b", ONE)], &["a", "b"]);
    std::fs::create_dir(dir.path().join("a")).expect("create a directory");
    let err = load(&source).expect_err("not a file");
    assert_eq!(err.path, dir.path().join("a"));
    assert!(matches!(err.error, ConfigError::NotAFile), "{err:?}");
}

#[test]
fn a_dangling_link_counts_as_missing() {
    let (dir, source) = search(&[("b", ONE)], &["a", "b"]);
    std::os::unix::fs::symlink(dir.path().join("gone"), dir.path().join("a")).expect("link");
    assert_eq!(found(&source).path, dir.path().join("b"));
}

#[test]
fn a_parent_that_is_a_file_is_an_error() {
    let (dir, source) = search(&[("f", ""), ("b", ONE)], &["f/config.toml", "b"]);
    let err = load(&source).expect_err("not a directory");
    assert_eq!(err.path, dir.path().join("f/config.toml"));
    assert!(matches!(err.error, ConfigError::Read(_)), "{err:?}");
}

#[test]
fn a_missing_explicit_file_is_an_error() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("none.toml");
    let err = load(&ConfigSource::Explicit(path.clone())).expect_err("missing");
    assert_eq!(err.path, path);
    assert!(matches!(err.error, ConfigError::Read(_)), "{err:?}");
}

#[test]
fn a_file_error_names_the_file_once() {
    let err = FileError {
        path: "/x.toml".into(),
        error: ConfigError::NotAFile,
    };
    assert_eq!(err.to_string(), "/x.toml: not a regular file");
}

#[test]
fn an_error_that_names_its_cause_has_no_source() {
    let err = load(&ConfigSource::Explicit("/nonexistent.toml".into())).expect_err("missing");
    assert_eq!(
        err.to_string(),
        "/nonexistent.toml: cannot read: No such file or directory (os error 2)"
    );
    assert!(err.source().is_none(), "{err:?}");
    assert!(err.error.source().is_none(), "{err:?}");
}

#[test]
fn paths_are_every_file_a_source_may_read() {
    let explicit = ConfigSource::Explicit("/x".into());
    assert_eq!(explicit.paths(), [PathBuf::from("/x")]);
    let paths = ["/a", "/b"].map(PathBuf::from);
    assert_eq!(ConfigSource::Search(paths.to_vec()).paths(), paths);
}

#[test]
fn loads_a_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("c.toml");
    std::fs::write(&path, ONE).expect("write");
    let file = found(&ConfigSource::Explicit(path.clone()));
    assert_eq!(file.path, path);
    assert_eq!(file.config.options.base_index, 1);
}

#[test]
fn refuses_non_regular_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    for path in [Path::new("/dev/null"), dir.path()] {
        let err = load(&ConfigSource::Explicit(path.to_path_buf())).expect_err("refused");
        assert!(matches!(err.error, ConfigError::NotAFile), "{err:?}");
    }
}

fn load_file_of_len(len: usize) -> Result<Option<ConfigFile>, FileError> {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("sized.toml");
    std::fs::write(&path, vec![b'#'; len]).expect("write");
    load(&ConfigSource::Explicit(path))
}

#[test]
fn refuses_oversized_file() {
    let err = load_file_of_len(1024 * 1024 + 1).expect_err("refused");
    assert!(matches!(err.error, ConfigError::TooLarge), "{err:?}");
}

#[test]
fn accepts_a_file_of_exactly_the_limit() {
    assert!(load_file_of_len(1024 * 1024).is_ok());
}

#[test]
fn load_reads_the_object_it_checked() {
    let dir = tempfile::tempdir().expect("tempdir");
    let fifo = dir.path().join("config.toml");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .expect("run mkfifo");
    assert!(made.success(), "mkfifo failed");
    let err = read_regular_file(&fifo).expect_err("a FIFO is refused");
    assert!(matches!(err, ConfigError::NotAFile), "{err:?}");
    assert_eq!(err.to_string(), "not a regular file");
}

#[test]
fn main_pane_options_parse_and_reject_percentages() {
    let defaults = parse("").expect("parses").options;
    assert_eq!(defaults.main_pane_width, 80);
    assert_eq!(defaults.main_pane_height, 24);
    let set = parse("[options]\nmain-pane-width = 60\nmain-pane-height = 12").expect("parses");
    assert_eq!(set.options.main_pane_width, 60);
    assert_eq!(set.options.main_pane_height, 12);
    let err = parse("[options]\nmain-pane-width = \"60%\"").expect_err("rejected");
    let ConfigError::Syntax(message) = err else {
        panic!("expected Syntax, got {err:?}");
    };
    assert!(message.contains("main-pane-width"), "{message}");
}

#[test]
fn copy_mode_options_default_and_parse() {
    let d = Config::default().options;
    assert_eq!(d.mode_keys, ModeKeys::Emacs);
    assert_eq!(d.mode_style, "bg=yellow,fg=black");
    assert_eq!(d.word_separators, "!\"#$%&'()*+,-./:;<=>?@[\\]^`{|}~");
    let c: Config = toml::from_str("[options]\nmode-keys = \"vi\"").unwrap();
    assert_eq!(c.options.mode_keys, ModeKeys::Vi);
    let err = toml::from_str::<Config>("[options]\nmode-keys = \"vim\"").unwrap_err();
    assert!(err.to_string().contains("emacs") && err.to_string().contains("vi"));
}

#[test]
fn search_options_default_and_parse() {
    let d = Config::default().options;
    assert!(d.wrap_search);
    assert_eq!(d.copy_mode_match_style, "bg=cyan,fg=black");
    assert_eq!(d.copy_mode_current_match_style, "bg=magenta,fg=black");
    let c: Config = toml::from_str(
        "[options]\nwrap-search = false\ncopy-mode-match-style = \"bg=red\"\ncopy-mode-current-match-style = \"reverse\"\n",
    )
    .unwrap();
    assert!(!c.options.wrap_search);
    assert_eq!(c.options.copy_mode_match_style, "bg=red");
    assert_eq!(c.options.copy_mode_current_match_style, "reverse");
    assert!(toml::from_str::<Config>("[options]\nwrap-search = \"yes\"\n").is_err());
}

/// The binding of `key` in `table` that wins: the last one in `specs`.
fn bound_in<'a>(specs: &'a [BindingSpec], table: &Table, key: &str) -> Option<&'a BindingSpec> {
    specs.iter().rfind(|s| s.table == *table && s.key == key)
}

#[test]
fn copy_mode_tables_have_defaults_the_user_can_override_and_unbind() {
    let config = parse(
        "[key-tables.copy-mode-vi]\ny = \"send-keys -X copy-selection-and-cancel\"\nv = \"none\"\n",
    )
    .unwrap();
    let specs = config.bindings().unwrap();
    let vi = |key: &str| bound_in(&specs, &Table::CopyModeVi, key).unwrap();
    let y = vi("y");
    assert_eq!(
        y.command.as_deref(),
        Some("send-keys -X copy-selection-and-cancel")
    );
    assert!(y.origin.is_user());
    assert_eq!(vi("v").command, None);
    let j = vi("j");
    assert_eq!(j.command.as_deref(), Some("send-keys -X cursor-down"));
    assert!(!j.origin.is_user());
    assert_eq!(
        j.origin.to_string(),
        "default binding in copy-mode-vi for cursor-down"
    );
    assert!(bound_in(&specs, &Table::CopyMode, "C-Space").is_some());
    assert_eq!(config.key_tables().unwrap(), Vec::<String>::new());
}

#[test]
fn copy_mode_tables_bind_the_search_keys() {
    let specs = parse("").unwrap().bindings().unwrap();
    let command =
        |table: &Table, key: &str| bound_in(&specs, table, key).and_then(|s| s.command.clone());
    for (table, keys) in [
        (Table::CopyModeVi, ["/", "?", "n", "N"]),
        (Table::CopyMode, ["C-s", "C-r", "n", "N"]),
    ] {
        let names = [
            "search-forward",
            "search-backward",
            "search-again",
            "search-reverse",
        ];
        for (key, name) in keys.into_iter().zip(names) {
            assert_eq!(
                command(&table, key),
                Some(format!("send-keys -X {name}")),
                "{key}"
            );
        }
    }
}
