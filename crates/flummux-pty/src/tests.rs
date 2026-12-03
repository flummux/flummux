use std::collections::BTreeSet;
use std::process::ExitStatus;
use std::time::Duration;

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
        cwd: None,
        env: vec![("PATH".into(), "/usr/bin:/bin".into())],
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
    let (mut reader, _writer, mut child) = start(argv);
    let out = read_all(&mut reader).await;
    assert!(wait(&mut child).await.success(), "{argv:?} failed: {out}");
    out
}

async fn run_sh(script: &str) -> String {
    run(&["/bin/sh", "-c", script]).await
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

#[tokio::test]
async fn no_fds_leak_into_child() {
    // A plain child shows what any child inherits from the test harness
    // (normally only 0, 1 and 2), so the PTY child must match it exactly.
    let baseline = std::process::Command::new("/bin/ls")
        .arg(FD_DIR)
        .env_clear()
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .expect("ls runs");
    let baseline = fd_set(&String::from_utf8_lossy(&baseline.stdout));
    let in_pty = fd_set(&run(&["/bin/ls", FD_DIR]).await);
    assert!(in_pty.is_superset(&BTreeSet::from([0, 1, 2])), "{in_pty:?}");
    assert_eq!(in_pty, baseline);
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
async fn foreground_is_the_shell_then_the_child() {
    let (pty, mut child) = spawn(&command(&["/bin/sh", "-c", "exec cat"]), SIZE).unwrap();
    let probe = pty.foreground();
    let (mut reader, mut writer) = pty.split();
    // The terminal echoes the line, and `cat` prints it again once it has
    // replaced the shell, so a second copy means the exec is done.
    writer.write_all(b"up\n").await.unwrap();
    read_until(&mut reader, "up", 2).await;
    assert_eq!(probe.command().as_deref(), Some("cat"));
    drop((probe, reader, writer));
    wait(&mut child).await;
}

#[tokio::test]
async fn foreground_none_after_exit() {
    let (pty, mut child) = spawn(&command(&["/bin/sh", "-c", "printf done"]), SIZE).unwrap();
    let probe = pty.foreground();
    let (mut reader, _writer) = pty.split();
    read_all(&mut reader).await;
    wait(&mut child).await;
    assert_eq!(probe.command(), None);
}
