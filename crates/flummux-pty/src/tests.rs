use std::collections::BTreeSet;
use std::os::fd::OwnedFd;
#[cfg(not(target_os = "linux"))]
use std::os::unix::process::ExitStatusExt;
use std::process::ExitStatus;
use std::time::Duration;

use nix::sys::signal::{SigSet, SigmaskHow};
use rustix::process::{Resource, Rlimit, Signal, getpid, getrlimit, kill_process, setrlimit};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::time::timeout;

use super::*;

const SIZE: PtySize = PtySize { cols: 80, rows: 24 };
/// Only a guard against hangs: every wait below ends on a condition.
const GUARD: Duration = Duration::from_secs(10);

/// A command with a fixed environment, independent of the host's.
fn command(argv: &[&str]) -> PtyCommand {
    PtyCommand {
        argv: argv.iter().map(OsString::from).collect(),
        arg0: None,
        cwd: None,
        env: vec![("PATH".into(), "/usr/bin:/bin".into())],
        unset: Vec::new(),
        clear_env: true,
    }
}

fn start(argv: &[&str]) -> (PtyReader, PtyWriter, Child) {
    let (pty, child) = spawn(&command(argv), SIZE).expect("spawn succeeds");
    let (reader, writer) = pty.split();
    (reader, writer, child)
}

fn start_sh(script: &str) -> (PtyReader, PtyWriter, Child) {
    start(&["/bin/sh", "-c", script])
}

/// Reads until `needle` has appeared `count` times, returning all output.
async fn read_until(reader: &mut PtyReader, needle: &str, count: usize) -> String {
    let mut seen = Vec::new();
    let read = async {
        while String::from_utf8_lossy(&seen).matches(needle).count() < count {
            let mut chunk = [0; 1024];
            let n = reader.read(&mut chunk).await.expect("read succeeds");
            assert_ne!(n, 0, "EOF before {needle:?}: {seen:?}");
            seen.extend_from_slice(&chunk[..n]);
        }
    };
    timeout(GUARD, read).await.expect("output arrives in time");
    String::from_utf8_lossy(&seen).into_owned()
}

async fn read_all(reader: &mut PtyReader) -> String {
    let mut out = Vec::new();
    timeout(GUARD, reader.read_to_end(&mut out))
        .await
        .expect("EOF arrives in time")
        .expect("read to EOF succeeds");
    String::from_utf8_lossy(&out).into_owned()
}

async fn wait(child: &mut Child) -> ExitStatus {
    timeout(GUARD, child.wait())
        .await
        .expect("child exits in time")
        .expect("wait succeeds")
}

/// Runs a command to completion, returning its output once it has exited.
async fn run(argv: &[&str]) -> String {
    run_command(&command(argv)).await
}

/// Runs a built command to completion, returning its output.
async fn run_command(cmd: &PtyCommand) -> String {
    let (pty, mut child) = spawn(cmd, SIZE).expect("spawn succeeds");
    let (mut reader, _writer) = pty.split();
    let out = read_all(&mut reader).await;
    let argv = &cmd.argv;
    assert!(wait(&mut child).await.success(), "{argv:?} failed: {out}");
    out
}

async fn run_sh(script: &str) -> String {
    run(&["/bin/sh", "-c", script]).await
}

/// Prints the shell's `$0`, which `sh -c` takes from argv[0].
const PRINT_ARGV0: &str = r#"printf '[%s]' "$0""#;

#[tokio::test]
async fn arg0_is_the_name_the_child_sees() {
    let mut cmd = command(&["/bin/sh", "-c", PRINT_ARGV0]);
    cmd.arg0 = Some("fx-arg0".into());
    let out = run_command(&cmd).await;
    assert!(out.contains("[fx-arg0]"), "{out}");
}

#[tokio::test]
async fn without_arg0_the_child_sees_its_program() {
    let out = run_sh(PRINT_ARGV0).await;
    assert!(out.contains("[/bin/sh]"), "{out}");
}

#[tokio::test]
async fn pwd_is_the_directory_the_child_starts_in() {
    let mut cmd = command(&["/usr/bin/printenv", "PWD"]);
    cmd.env.push(("PWD".into(), "/stale".into()));
    cmd.cwd = Some("/usr/bin".into());
    let out = run_command(&cmd).await;
    assert_eq!(out.trim_end(), "/usr/bin");
}

#[tokio::test]
async fn an_unset_variable_is_not_inherited() {
    let inherits_path = |unset: Vec<OsString>| async move {
        let cmd = PtyCommand {
            env: Vec::new(),
            unset,
            clear_env: false,
            ..command(&["/usr/bin/env"])
        };
        let out = run_command(&cmd).await;
        out.lines().any(|line| line.starts_with("PATH="))
    };
    assert!(inherits_path(Vec::new()).await);
    assert!(!inherits_path(vec!["PATH".into()]).await);
}

#[tokio::test]
async fn child_output_is_readable() {
    assert!(run_sh("printf hi").await.contains("hi"));
}

#[tokio::test]
async fn eof_after_child_exits_is_clean() {
    let (mut reader, _writer, mut child) = start_sh("printf bye");
    assert!(read_all(&mut reader).await.contains("bye"));
    // Reading again after EOF stays at EOF instead of surfacing `EIO`.
    let mut rest = [0; 16];
    assert_eq!(reader.read(&mut rest).await.expect("read after EOF"), 0);
    assert!(wait(&mut child).await.success());
}

#[tokio::test]
async fn writes_reach_the_child() {
    let (mut reader, mut writer, mut child) = start(&["/bin/cat"]);
    writer.write_all(b"ping\n").await.expect("write succeeds");
    // Once from the terminal's echo and once from cat itself.
    read_until(&mut reader, "ping", 2).await;
    drop((reader, writer));
    wait(&mut child).await;
}

#[tokio::test]
async fn initial_size_and_resize_apply() {
    let (mut reader, mut writer, mut child) = start_sh("stty size; read _; stty size");
    read_until(&mut reader, "24 80", 1).await;
    writer
        .resize(PtySize {
            cols: 100,
            rows: 30,
        })
        .expect("resize succeeds");
    writer.write_all(b"\n").await.expect("write succeeds");
    assert!(read_all(&mut reader).await.contains("30 100"));
    assert!(wait(&mut child).await.success());
}

#[tokio::test]
async fn child_has_controlling_terminal() {
    let out = run_sh("tty && test -t 0 && printf CTTY:$(ps -o tty= -p $$)").await;
    assert!(out.contains("/dev/"), "{out}");
    let (_, tty) = out.split_once("CTTY:").expect("ps ran");
    let tty = tty.trim();
    // `ps` shows `?` (Linux) or `??` (macOS) for no controlling terminal.
    assert!(!tty.is_empty() && !tty.starts_with('?'), "{out}");
}

/// Linux `ps` reports the session id directly.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn child_is_session_leader() {
    let out = run_sh("ps -o sid= -p $$; echo $$").await;
    let ids: Vec<&str> = out.split_whitespace().collect();
    assert!(ids.len() == 2 && ids[0] == ids[1], "{out}");
}

/// macOS `ps` has no session id column, but flags session leaders with `s`.
#[cfg(not(target_os = "linux"))]
#[tokio::test]
async fn child_is_session_leader() {
    let out = run_sh("ps -o stat= -p $$").await;
    assert!(out.contains('s'), "{out}");
}

#[tokio::test]
async fn sigpipe_is_default_in_child() {
    let out = run_sh("yes | head -n1; printf END").await;
    assert!(out.contains('y') && out.contains("END"), "{out}");
    assert!(!out.contains("Broken pipe"), "{out}");
}

/// Starts a pane that shows whether `signal` takes its default action.
#[cfg(target_os = "linux")]
fn start_probe(_signal: &str) -> (PtyReader, PtyWriter, Child) {
    start(&["/bin/cat", "/proc/self/status"])
}

/// macOS `ps` reports neither ignored nor blocked signals, so the pane
/// signals its own process group, which holds only itself since it leads a
/// new session.
#[cfg(not(target_os = "linux"))]
fn start_probe(signal: &str) -> (PtyReader, PtyWriter, Child) {
    start(&["/bin/kill", "-s", signal, "0"])
}

/// Signals 1 to 31, as bits of a `/proc` mask.
#[cfg(target_os = "linux")]
const STANDARD_SIGNALS: u64 = 0x7fff_ffff;

/// Linux checks every standard signal, `SIGQUIT` included, not only `signal`.
#[cfg(target_os = "linux")]
async fn assert_takes_default_action(probe: (PtyReader, PtyWriter, Child), _signal: Signal) {
    let (mut reader, _writer, mut child) = probe;
    let status = read_all(&mut reader).await;
    assert!(wait(&mut child).await.success(), "{status}");
    let mask = |field: &str| {
        let hex = status
            .lines()
            .find_map(|line| line.strip_prefix(field))
            .unwrap_or_else(|| panic!("{field} is in {status}"));
        u64::from_str_radix(hex.trim(), 16).expect("a signal mask is hexadecimal")
    };
    let ignored = mask("SigIgn:");
    let blocked = mask("SigBlk:");
    assert_eq!(ignored & STANDARD_SIGNALS, 0, "{status}");
    assert_eq!(blocked & STANDARD_SIGNALS, 0, "{status}");
}

#[cfg(not(target_os = "linux"))]
async fn assert_takes_default_action(probe: (PtyReader, PtyWriter, Child), signal: Signal) {
    let (mut reader, _writer, mut child) = probe;
    let out = read_all(&mut reader).await;
    let status = wait(&mut child).await;
    assert_eq!(status.signal(), Some(signal.as_raw()), "{status}: {out}");
}

/// Set in the process that [`rerun_alone`] starts.
const RERUN: &str = "FLUMMUX_PTY_TEST_RERUN";

/// Whether this process was started by [`rerun_alone`].
fn in_rerun() -> bool {
    std::env::var_os(RERUN).is_some()
}

/// Runs the test `test` of this file again and expects it to pass, alone in a
/// process that `/bin/sh` turns into after running `setup`. It is for a test
/// that needs process-wide state other tests must not see.
fn rerun_alone(test: &str, setup: &str) {
    let script = format!("{setup} && exec \"$0\" --exact tests::{test} --nocapture");
    let output = std::process::Command::new("/bin/sh")
        .args(["-c", &script])
        .arg(std::env::current_exe().expect("the test binary has a path"))
        .env(RERUN, "1")
        .output()
        .expect("the test binary runs again");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stdout}\n{stderr}");
    assert!(stdout.contains("1 passed"), "{stdout}\n{stderr}");
}

/// The case runs in a child of its own because changing this process's
/// dispositions would leak into other tests, and `trap ''` is the only way to
/// ignore a signal without code this file may not contain.
#[tokio::test]
async fn inherited_ignored_signals_are_reset() {
    if !in_rerun() {
        rerun_alone("inherited_ignored_signals_are_reset", "trap '' QUIT USR1");
        return;
    }
    kill_process(getpid(), Signal::USR1).expect("a process can signal itself");
    assert_takes_default_action(start_probe("USR1"), Signal::USR1).await;
}

#[tokio::test]
async fn inherited_blocked_signals_are_unblocked() {
    let mut usr2 = SigSet::empty();
    usr2.add(nix::sys::signal::Signal::SIGUSR2);
    let old = usr2
        .thread_swap_mask(SigmaskHow::SIG_BLOCK)
        .expect("blocking a signal succeeds");
    let probe = start_probe("USR2");
    old.thread_set_mask().expect("restoring the mask succeeds");
    assert_takes_default_action(probe, Signal::USR2).await;
}

#[cfg(target_os = "linux")]
const FD_DIR: &str = "/proc/self/fd";
#[cfg(not(target_os = "linux"))]
const FD_DIR: &str = "/dev/fd";

fn fd_set(listing: &str) -> BTreeSet<u32> {
    listing
        .split_whitespace()
        .map(|fd| fd.parse().expect("fd listing holds numbers"))
        .collect()
}

/// The descriptors of a child that is not started through this crate.
fn plain_child_fds() -> BTreeSet<u32> {
    let output = std::process::Command::new("/bin/ls")
        .arg(FD_DIR)
        .env_clear()
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .expect("ls runs");
    fd_set(&String::from_utf8_lossy(&output.stdout))
}

#[tokio::test]
async fn no_fds_leak_into_child() {
    // The harness may leak descriptors into a plain child, but never into a
    // pane, and the pane may hold nothing that the plain child lacks.
    let plain = plain_child_fds();
    let in_pty = fd_set(&run(&["/bin/ls", FD_DIR]).await);
    assert!(in_pty.is_superset(&BTreeSet::from([0, 1, 2])), "{in_pty:?}");
    assert!(
        in_pty.is_subset(&plain),
        "{in_pty:?}, a plain child has {plain:?}"
    );
}

/// Leaves `file` open under a number of at least `min` that children inherit.
fn inheritable(file: &std::fs::File, min: i32) -> OwnedFd {
    let fd = rustix::io::fcntl_dupfd_cloexec(file, min).expect("a number is free");
    rustix::io::fcntl_setfd(&fd, rustix::io::FdFlags::empty()).expect("the flag is cleared");
    fd
}

/// The soft limit is lowered below the high descriptor, which stays open, so
/// the limit does not bound the numbers a pane could inherit.
#[tokio::test]
async fn inherited_descriptors_do_not_reach_the_child() {
    const LOW: u32 = 9;
    const HIGH: u32 = 200;
    if !in_rerun() {
        rerun_alone(
            "inherited_descriptors_do_not_reach_the_child",
            &format!("exec {LOW}>/dev/null"),
        );
        return;
    }
    let file = std::fs::File::open("/dev/null").expect("/dev/null opens");
    let _high = inheritable(&file, HIGH.cast_signed());
    let lowered = Rlimit {
        current: Some(64),
        maximum: getrlimit(Resource::Nofile).maximum,
    };
    setrlimit(Resource::Nofile, lowered).expect("a soft limit can be lowered");
    let leaked = BTreeSet::from([LOW, HIGH]);
    let plain = plain_child_fds();
    assert!(
        plain.is_superset(&leaked),
        "a plain child inherits them: {plain:?}"
    );
    let in_pty = fd_set(&run(&["/bin/ls", FD_DIR]).await);
    assert!(in_pty.is_disjoint(&leaked), "{in_pty:?}");
}

/// What panes rely on where the kernel has no `close_range`.
#[cfg(target_os = "linux")]
#[test]
fn listed_descriptors_are_marked_close_on_exec() {
    // More than one read of the listing returns.
    const COUNT: usize = 150;
    if !in_rerun() {
        rerun_alone("listed_descriptors_are_marked_close_on_exec", ":");
        return;
    }
    let file = std::fs::File::open("/dev/null").expect("/dev/null opens");
    let open: Vec<_> = (0..COUNT).map(|_| inheritable(&file, 3)).collect();
    spawn::mark_listed().expect("/proc is mounted");
    for fd in &open {
        let flags = rustix::io::fcntl_getfd(fd).expect("still open");
        assert_eq!(flags, rustix::io::FdFlags::CLOEXEC, "{fd:?}");
    }
}

/// Other children of the process do not go through this crate's hook, so the
/// flag alone keeps a pane's terminal out of them.
#[test]
fn own_descriptors_are_close_on_exec() {
    let pair = open::open(SIZE).expect("a PTY opens");
    for fd in [&pair.master, &pair.slave] {
        let flags = rustix::io::fcntl_getfd(fd).expect("it is open");
        assert_eq!(flags, rustix::io::FdFlags::CLOEXEC, "{fd:?}");
    }
}

#[tokio::test]
async fn dropping_master_hangs_up_child() {
    let (mut reader, writer, mut child) =
        start_sh("trap 'exit 7' HUP; printf R; while :; do read _; done");
    read_until(&mut reader, "R", 1).await;
    drop((reader, writer));
    assert_eq!(wait(&mut child).await.code(), Some(7));
}

#[test]
fn empty_argv_is_rejected() {
    let result = spawn(&PtyCommand::default(), SIZE);
    assert!(matches!(result, Err(PtyError::EmptyCommand)));
}

#[tokio::test]
async fn a_missing_program_is_reported() {
    let result = spawn(&command(&["/nonexistent/program"]), SIZE);
    assert!(
        matches!(&result, Err(PtyError::Spawn(err)) if err.kind() == std::io::ErrorKind::NotFound),
        "{result:?}"
    );
}

#[tokio::test]
async fn foreground_is_the_exec_child() {
    let (pty, mut child) = spawn(&command(&["/bin/sh", "-c", "exec cat"]), SIZE).unwrap();
    let probe = pty.foreground();
    let (mut reader, mut writer) = pty.split();
    // The terminal echoes the line, and `cat` prints it again once it has
    // replaced the shell, so a second copy means the exec is done.
    writer.write_all(b"up\n").await.unwrap();
    read_until(&mut reader, "up", 2).await;
    assert_eq!(probe.command().as_deref(), Some("cat"));
    let pid = child.id().expect("not reaped yet");
    assert_eq!(probe.group(), Some(pid), "the child leads its own group");
    drop((probe, reader, writer));
    wait(&mut child).await;
}

#[tokio::test]
async fn the_directory_follows_the_foreground_process() {
    let script = "read _; cd bin; printf moved; read _";
    let mut cmd = command(&["/bin/sh", "-c", script]);
    cmd.cwd = Some("/usr".into());
    let (pty, mut child) = spawn(&cmd, SIZE).unwrap();
    let probe = pty.foreground();
    let (mut reader, mut writer) = pty.split();
    assert_eq!(probe.directory().as_deref(), Some("/usr"));
    writer.write_all(b"\n").await.unwrap();
    read_until(&mut reader, "moved", 1).await;
    assert_eq!(probe.directory().as_deref(), Some("/usr/bin"));
    drop((reader, writer));
    wait(&mut child).await;
}

/// What `read` gives of a probe while a shell started in `/usr` runs `job` in
/// the foreground, in a process group of its own. `job` prints `ready` and
/// then waits.
async fn probed_during(job: &str, read: fn(&ForegroundProbe) -> Option<String>) -> Option<String> {
    let mut cmd = command(&["/bin/sh", "-c", &format!("set -m; {job}; :")]);
    cmd.cwd = Some("/usr".into());
    let (pty, mut child) = spawn(&cmd, SIZE).unwrap();
    let probe = pty.foreground();
    let (mut reader, writer) = pty.split();
    read_until(&mut reader, "ready", 1).await;
    assert_ne!(probe.group(), child.id(), "the job has its own group");
    let answer = read(&probe);
    drop((reader, writer));
    wait(&mut child).await;
    answer
}

#[tokio::test]
async fn a_jobs_directory_comes_before_the_shells() {
    let job = "(cd bin; printf ready; read _ </dev/tty)";
    let directory = probed_during(job, ForegroundProbe::directory).await;
    assert_eq!(directory.as_deref(), Some("/usr/bin"));
}

#[tokio::test]
async fn the_shells_directory_stands_in_for_a_pipelines_ended_first_program() {
    let job = "true | { read _; cd bin; printf ready; read _ </dev/tty; }";
    let directory = probed_during(job, ForegroundProbe::directory).await;
    assert_eq!(directory.as_deref(), Some("/usr"));
}

#[tokio::test]
async fn a_jobs_name_comes_before_the_shells() {
    let job = r#"awk 'BEGIN { printf "ready"; fflush(); getline < "/dev/tty" }'"#;
    let name = probed_during(job, ForegroundProbe::command).await;
    assert_eq!(name.as_deref(), Some("awk"));
}

/// Linux still names a program that has ended until its parent reaps it, so
/// the job waits for that before it prints `ready`.
#[tokio::test]
async fn the_shells_name_stands_in_for_a_pipelines_ended_first_program() {
    let subshell = "(printf ready; read _ </dev/tty)";
    let shell = probed_during(subshell, ForegroundProbe::command).await;
    assert!(shell.is_some());
    let job = "sh -c 'echo $$' | { read first; while kill -0 $first 2>/dev/null; do :; done; \
               printf ready; read _ </dev/tty; }";
    assert_eq!(probed_during(job, ForegroundProbe::command).await, shell);
}

#[tokio::test]
async fn foreground_none_after_exit() {
    let (pty, mut child) = spawn(&command(&["/bin/sh", "-c", "printf done"]), SIZE).unwrap();
    let probe = pty.foreground();
    let (mut reader, _writer) = pty.split();
    read_all(&mut reader).await;
    wait(&mut child).await;
    assert_eq!(probe.command(), None);
    assert_eq!(probe.group(), None);
    assert_eq!(probe.directory(), None);
}

#[tokio::test]
async fn a_probe_does_not_keep_the_master_open() {
    let (pty, mut child) = spawn(&command(&["/bin/cat"]), SIZE).unwrap();
    let probe = pty.foreground();
    drop(pty.split());
    wait(&mut child).await;
    assert_eq!(probe.command(), None);
    assert_eq!(probe.group(), None);
    assert_eq!(probe.directory(), None);
}

/// `_POSIX_VDISABLE`, which differs between the platforms.
#[cfg(target_os = "macos")]
const DISABLED: u8 = 0xff;
#[cfg(target_os = "linux")]
const DISABLED: u8 = 0;

fn assert_flags(t: &rustix::termios::Termios) {
    use rustix::termios::{ControlModes as C, InputModes as I, LocalModes as L, OutputModes as O};
    assert_eq!(t.input_modes, I::ICRNL | I::IXON | I::IUTF8);
    assert_eq!(t.output_modes, O::OPOST | O::ONLCR);
    let cooked = [
        L::ISIG,
        L::ICANON,
        L::IEXTEN,
        L::ECHO,
        L::ECHOE,
        L::ECHOK,
        L::ECHOCTL,
        L::ECHOKE,
    ];
    assert_eq!(
        t.local_modes,
        cooked.into_iter().fold(L::empty(), |a, b| a | b)
    );
    assert!(t.control_modes.contains(C::CS8 | C::CREAD | C::HUPCL));
    assert!(
        !t.control_modes
            .intersects(C::PARENB | C::CSTOPB | C::CLOCAL)
    );
    assert_eq!((t.input_speed(), t.output_speed()), (38400, 38400));
}

fn codes<const N: usize>(
    t: &rustix::termios::Termios,
    indices: [rustix::termios::SpecialCodeIndex; N],
) -> [u8; N] {
    indices.map(|index| t.special_codes[index])
}

fn assert_control_characters(t: &rustix::termios::Termios) {
    use rustix::termios::SpecialCodeIndex as V;
    assert_eq!(
        codes(t, [V::VINTR, V::VQUIT, V::VSUSP, V::VEOF]),
        [0x03, 0x1c, 0x1a, 0x04]
    );
    assert_eq!(
        codes(t, [V::VERASE, V::VKILL, V::VWERASE, V::VREPRINT, V::VLNEXT]),
        [0x7f, 0x15, 0x17, 0x12, 0x16]
    );
    assert_eq!(
        codes(t, [V::VSTART, V::VSTOP, V::VDISCARD]),
        [0x11, 0x13, 0x0f]
    );
    assert_eq!(
        codes(t, [V::VEOL, V::VEOL2, V::VMIN, V::VTIME]),
        [DISABLED, DISABLED, 1, 0]
    );
    #[cfg(target_os = "macos")]
    assert_eq!(codes(t, [V::VDSUSP, V::VSTATUS]), [0x19, 0x14]);
    #[cfg(target_os = "linux")]
    assert_eq!(codes(t, [V::VSWTC]), [0]);
    assert_eq!(t.special_codes[V::VERASE], ERASE);
}

#[test]
fn slave_attributes_are_explicit() {
    let pair = open::open(SIZE).expect("open succeeds");
    let t = rustix::termios::tcgetattr(&pair.slave).expect("tcgetattr succeeds");
    assert_flags(&t);
    assert_control_characters(&t);
}

#[tokio::test]
async fn erase_removes_a_whole_utf8_character() {
    let (mut reader, mut writer, mut child) = start_sh(r#"read line; printf '<%s>' "$line""#);
    writer
        .write_all("é\x7fx\n".as_bytes())
        .await
        .expect("write succeeds");
    let out = read_all(&mut reader).await;
    assert!(out.contains("<x>"), "{out:?}");
    assert!(wait(&mut child).await.success());
}
