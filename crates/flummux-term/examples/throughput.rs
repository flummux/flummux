//! Measures how fast a [`Terminal`] takes output: 64 MiB each of plain
//! text, SGR-heavy text and CJK text, fed in 64 KiB reads to an 80 x 24
//! screen with 10 000 lines of history. Prints MiB/s for each to stderr.
//!
//! Run it with `cargo run --release -p flummux-term --example throughput`.

use std::fmt::Write as _;
use std::hint::black_box;
use std::time::Instant;

use flummux_term::{Config, Size, Terminal};

/// Makes the `n`th line of a stream.
type Line = fn(usize) -> String;

/// MiB fed per stream.
const MIB_PER_STREAM: u32 = 64;

/// Bytes per read, about what a pseudoterminal hands over at once.
const READ: usize = 64 * 1024;

fn main() {
    let streams: [(&str, Line); 3] = [
        ("plain text", plain_line),
        ("SGR-heavy", sgr_line),
        ("CJK", cjk_line),
    ];
    for (name, line) in streams {
        report(name, &stream(line));
    }
}

/// `MIB_PER_STREAM` MiB of output, made of numbered lines from `line`.
fn stream(line: Line) -> Vec<u8> {
    let target = usize::try_from(MIB_PER_STREAM).unwrap_or(usize::MAX) << 20;
    let mut out = Vec::with_capacity(target);
    let mut n = 0;
    while out.len() < target {
        out.extend_from_slice(line(n).as_bytes());
        n += 1;
    }
    out.truncate(target);
    out
}

/// A line of a build log: ASCII words, some longer than the screen.
fn plain_line(n: usize) -> String {
    let words = "compiling crate module function the quick brown fox jumps over";
    format!("{n:>8} {}\r\n", words.repeat(1 + n % 3))
}

/// A line of coloured output, as `ls --color` or a test runner writes:
/// a colour change every word.
fn sgr_line(n: usize) -> String {
    let mut line = String::new();
    for word in 0..10 {
        let colour = 31 + (n + word) % 7;
        let _ = write!(
            line,
            "\x1b[1;{colour}mword{word}\x1b[0m \x1b[38;5;{}m.",
            n % 256
        );
    }
    line.push_str("\x1b[0m\r\n");
    line
}

/// A line of Chinese, Japanese and Korean text, every character wide.
fn cjk_line(n: usize) -> String {
    format!("{n:>8} 日本語のテキスト 中文字体显示 한국어 텍스트입니다\r\n")
}

/// Feeds `bytes` to a fresh terminal and prints how fast it went.
#[expect(clippy::print_stderr, reason = "the example reports on stderr")]
fn report(name: &str, bytes: &[u8]) {
    let config = Config { history: 10_000 };
    let mut term = Terminal::new(Size::new(80, 24), config);
    let start = Instant::now();
    for read in bytes.chunks(READ) {
        black_box(term.feed(read));
    }
    let secs = start.elapsed().as_secs_f64();
    let rate = f64::from(MIB_PER_STREAM) / secs;
    eprintln!("{name:>12}: {rate:8.1} MiB/s ({MIB_PER_STREAM} MiB in {secs:.2} s)");
}
