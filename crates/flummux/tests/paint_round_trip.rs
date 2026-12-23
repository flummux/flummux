//! Paint round trips: program output is fed to a pane's emulator, every frame
//! the server would send for it is painted as the client paints it, and the
//! painted bytes are fed to a second emulator standing for the host terminal.
//! After every paint the two screens must hold the same cells and cursor,
//! whether the frames are painted one by one or folded from any point.
//! Two tests have the host draw a character at another width; there only that
//! character's columns, or at the right edge the end of its own row, may
//! differ.
#![cfg(test)]

use std::fmt::Write as _;

use flummux_client::FramePainter;
use flummux_protocol::{Cell, FrameUpdate, MAX_ZEROWIDTH, Size};
use flummux_server::LonePane;

/// Scrollback kept by the pane; hosts keep none, since only the screen is
/// compared.
const HISTORY: usize = 100;

/// One thing done to the pane, after which a frame is taken.
enum Act<'a> {
    /// Program output fed to the pane.
    Output(&'a [u8]),
    /// A new size for the pane, in columns and rows.
    Resize(u16, u16),
}

/// The cell the host is expected to hold where the pane holds `cell`. The
/// emulator marks the blank a tab starts from with `'\t'` for copy mode, and
/// the painter draws it as a space because the host would act on a raw tab.
fn painted(cell: &Cell) -> Cell {
    if cell.ch == '\t' {
        Cell {
            ch: ' ',
            ..cell.clone()
        }
    } else {
        cell.clone()
    }
}

/// Each row's base characters, escaped so that a raw tab shows.
fn base_rows(pane: &LonePane) -> String {
    let cells = pane.cells();
    let mut rows = String::new();
    for row in cells.chunks(usize::from(pane.size().cols)) {
        let chars = row.iter().map(|cell| cell.ch).collect::<String>();
        writeln!(rows, "  {chars:?}").expect("writing to a String cannot fail");
    }
    rows
}

/// Asserts that `host` shows what `pane` holds: the size, every cell under
/// the one rule of [`painted`], and the cursor.
fn assert_same_screen(pane: &LonePane, host: &LonePane, at: &str) {
    assert_eq!(host.size(), pane.size(), "{at}: the sizes differ");
    let cols = usize::from(pane.size().cols);
    let expected = pane.cells().iter().map(painted).collect::<Vec<_>>();
    let actual = host.cells();
    if let Some(i) = (0..expected.len()).find(|&i| actual[i] != expected[i]) {
        panic!(
            "{at}: cell (row {}, col {}) differs\n  expected {:?}\n  actual   {:?}\npane:\n{}host:\n{}",
            i / cols,
            i % cols,
            expected[i],
            actual[i],
            base_rows(pane),
            base_rows(host),
        );
    }
    assert_eq!(host.cursor(), pane.cursor(), "{at}: the cursors differ");
}

/// Paints `frames` on `host` as a client that received them before painting
/// would, after resizing `host` as a host terminal is resized before the
/// frames for its new size arrive.
fn paint_on(host: &mut LonePane, painter: &mut FramePainter, frames: Vec<FrameUpdate>) {
    let Some(last) = frames.last() else {
        return;
    };
    if host.size() != last.size {
        host.resize(last.size);
    }
    let mut bytes = Vec::new();
    let written = match frames.as_slice() {
        [frame] => painter.paint(&mut bytes, frame),
        _ => painter.paint_folded(&mut bytes, frames),
    };
    written.expect("writing to a Vec cannot fail");
    host.feed(&bytes);
}

/// Applies `acts` to a fresh pane, painting each frame on a host as it comes,
/// and returns the pane and every frame.
fn one_by_one(name: &str, size: (u16, u16), acts: &[Act<'_>]) -> (LonePane, Vec<FrameUpdate>) {
    let mut pane = LonePane::new(Size::new(size.0, size.1), HISTORY);
    let mut host = LonePane::new(pane.size(), 0);
    let mut painter = FramePainter::new();
    let mut frames = Vec::new();
    for (index, act) in acts.iter().enumerate() {
        match act {
            Act::Output(bytes) => {
                pane.feed(bytes);
            }
            Act::Resize(cols, rows) => pane.resize(Size::new(*cols, *rows)),
        }
        let frame = pane.frame();
        assert_eq!(
            frame.full,
            index == 0 || matches!(act, Act::Resize(..)),
            "{name}, act {index}: the frame is full only first and after a resize"
        );
        frames.push(frame.clone());
        paint_on(&mut host, &mut painter, vec![frame]);
        assert_same_screen(&pane, &host, &format!("{name}, act {index}, one by one"));
    }
    (pane, frames)
}

/// Checks that `acts` paint what the pane holds after each frame painted one
/// by one, and after the frames from each of `fold_at` on are folded into one
/// paint.
fn round_trip(
    name: &str,
    size: (u16, u16),
    acts: &[Act<'_>],
    fold_at: impl IntoIterator<Item = usize>,
) {
    let (pane, frames) = one_by_one(name, size, acts);
    for split in fold_at {
        let mut host = LonePane::new(frames[0].size, 0);
        let mut painter = FramePainter::new();
        for frame in &frames[..split] {
            paint_on(&mut host, &mut painter, vec![frame.clone()]);
        }
        paint_on(&mut host, &mut painter, frames[split..].to_vec());
        assert_same_screen(&pane, &host, &format!("{name}, folded from {split}"));
    }
}

#[test]
fn tab_cells_paint_as_the_blanks_they_stand_for() {
    let acts = [
        Act::Output(b"a\tb"),
        Act::Output(b"\r\n\tx"),
        Act::Output(b"\x1b[1;3H\t"),
        Act::Output(b"\x1b[1;2Hz"),
    ];
    round_trip("tab", (20, 3), &acts, 0..acts.len());
}

#[test]
fn wide_characters_at_the_edge_at_run_boundaries_and_overwritten() {
    let acts = [
        Act::Output("中文字体".as_bytes()),
        Act::Output(b"\x1b[1;2Hx"),
        Act::Output(b"\x1b[1;3Hy"),
        Act::Output("\x1b[1;6H新".as_bytes()),
        Act::Output("\x1b[2;1Habcdefg中".as_bytes()),
        Act::Output("\x1b[4;7H界".as_bytes()),
        Act::Output(b"\x1b[3;1Hpq"),
        Act::Output("\x1b[4;1H中文\x1b[4;2Hc".as_bytes()),
    ];
    round_trip("wide", (8, 4), &acts, 0..acts.len());
}

#[test]
fn every_attribute_and_colour_kind_survives_the_paint() {
    let acts = [
        Act::Output(
            b"\x1b[1mB\x1b[0m\x1b[2mD\x1b[0m\x1b[3mI\x1b[0m\x1b[4mU\x1b[0m\x1b[5mK\x1b[0m\x1b[7mR\x1b[0m\x1b[8mH\x1b[0m\x1b[9mS\x1b[0m\x1b[1;2;3;4;5;7;8;9mA\x1b[22mb\x1b[23mc\x1b[24md\x1b[25me\x1b[27mf\x1b[28mg\x1b[29mh\x1b[0m",
        ),
        Act::Output(
            b"\r\n\x1b[31ma\x1b[42mb\x1b[93mc\x1b[104md\x1b[38;5;0me\x1b[38;5;16mf\x1b[38;5;231mg\x1b[48;5;255mh\x1b[38;2;1;2;3mi\x1b[48;2;250;128;0mj\x1b[38:2::9:8:7mk\x1b[39ml\x1b[49mm\x1b[0m",
        ),
        Act::Output(b"\r\n\x1b[44m\x1b[K\x1b[2;5H\x1b[41m\x1b[3X\x1b[0m"),
        Act::Output(b"\x1b[1;1H\x1b[38;5;200;1mB\x1b[0m"),
        Act::Output("\x1b[5;1H\x1b[7;38;2;10;20;30m中\x1b[0m".as_bytes()),
    ];
    round_trip("sgr", (40, 6), &acts, 0..acts.len());
}

#[test]
fn combining_marks_stay_on_their_cells() {
    let over_the_cap = format!("\x1b[3;1Hx{}", "\u{301}".repeat(MAX_ZEROWIDTH + 1));
    let acts = [
        Act::Output("e\u{301}a\u{301}\u{302}\u{303}中\u{301}".as_bytes()),
        Act::Output("\x1b[2;1H\u{301}".as_bytes()),
        Act::Output("\x1b[1;2H\u{304}".as_bytes()),
        Act::Output(over_the_cap.as_bytes()),
        Act::Output("\x1b[2;12Hz\u{301}".as_bytes()),
        Act::Output(b"\x1b[1;1Hq"),
    ];
    round_trip("marks", (12, 3), &acts, 0..acts.len());
}

#[test]
fn an_emoji_of_several_characters_reaches_the_host_whole() {
    let acts = [
        Act::Output("\u{26a0}".as_bytes()),
        Act::Output("\u{fe0f}x".as_bytes()),
        Act::Output("\x1b[2;1H👨\u{200d}".as_bytes()),
        Act::Output("👩\u{200d}👧|".as_bytes()),
        Act::Output("\x1b[3;1H🇫".as_bytes()),
        Act::Output("🇷🇩🇪👍🏽".as_bytes()),
        Act::Output("\x1b[4;12H\u{26a0}\u{fe0f}".as_bytes()),
        Act::Output("\x1b[1;1H\x1b[4h\u{2764}\u{fe0f}\x1b[4l".as_bytes()),
        Act::Output(b"\x1b[2;2Hz"),
        Act::Resize(7, 4),
    ];
    round_trip("emoji", (12, 4), &acts, 0..acts.len());
}

/// Paints a frame after each of `outputs` on a host that sees `drawn` wherever
/// the client writes `cluster`, and returns the cells, as (row, column), where
/// the host then differs from the pane.
fn cells_off(cluster: &str, drawn: &str, outputs: &[&str]) -> Vec<(usize, usize)> {
    const COLS: u16 = 24;
    let mut pane = LonePane::new(Size::new(COLS, 2), HISTORY);
    let mut host = LonePane::new(pane.size(), 0);
    let mut painter = FramePainter::new();
    let mut bytes = Vec::new();
    for output in outputs {
        pane.feed(output.as_bytes());
        painter
            .paint(&mut bytes, &pane.frame())
            .expect("writing to a Vec cannot fail");
    }
    let bytes = String::from_utf8(bytes).expect("the client writes UTF-8");
    assert!(bytes.contains(cluster), "{cluster:?} is split in {bytes:?}");
    host.feed(bytes.replace(cluster, drawn).as_bytes());
    assert_eq!(host.cursor(), pane.cursor(), "{cluster:?}: the cursors");
    let (pane, host) = (pane.cells(), host.cells());
    (0..pane.len())
        .filter(|&i| host[i] != pane[i])
        .map(|i| (i / usize::from(COLS), i % usize::from(COLS)))
        .collect()
}

#[test]
fn a_cluster_the_host_draws_at_another_width_costs_only_its_own_columns() {
    // What starts the row, the part of it the host judges differently, what
    // the host draws for that part, and the columns the pane gives the part.
    let cases = [
        ("\u{26a0}\u{fe0f}", "\u{26a0}\u{fe0f}", "x", 0..2),
        ("1\u{fe0f}\u{20e3}", "1\u{fe0f}\u{20e3}", "x", 0..2),
        (
            "👨\u{200d}👩\u{200d}👧",
            "👨\u{200d}👩\u{200d}👧",
            "界界界",
            0..2,
        ),
        ("👍🏽", "👍🏽", "界界", 0..2),
        ("👍", "👍", "x", 0..2),
        ("│", "│", "界", 0..1),
        ("🇩🇪", "🇩🇪", "x", 0..2),
        ("🇩🇪", "🇩🇪", "界界", 0..2),
    ];
    // A full frame of the row, then the row painted over a filled one.
    let filled = "#".repeat(24);
    for (start, cluster, drawn, own) in cases {
        let row = format!("\x1b[H{start} warn|right pane\x1b[K");
        for outputs in [&[row.as_str()][..], &[&filled, &row]] {
            let off = cells_off(cluster, drawn, outputs);
            assert!(
                off.iter().all(|(row, col)| *row == 0 && own.contains(col)),
                "{cluster:?} drawn as {drawn:?} in {start:?}: {off:?}"
            );
        }
    }
}

#[test]
fn a_cluster_the_host_draws_wider_at_the_right_edge_stays_on_its_row() {
    // The column the cluster starts in, counted from 1 on a row of 24, the
    // cluster, and what the host draws for it.
    let cases = [
        (23, "👨\u{200d}👩\u{200d}👧", "界界界"),
        (23, "👍🏽", "界界"),
        (23, "🇩🇪", "界界"),
        (24, "│", "界"),
        (24, "\u{647}\u{200d}\u{647}", "界"),
        (24, "c\u{ad}", "c-"),
    ];
    for (start, cluster, drawn) in cases {
        let output = format!("first\x1b[2;1Hlast\x1b[2;{start}H{cluster}");
        let off = cells_off(cluster, drawn, &[&output]);
        assert!(
            off.iter().all(|&(row, col)| row == 1 && col + 1 >= start),
            "{cluster:?} drawn as {drawn:?}: {off:?}"
        );
    }
}

#[test]
fn the_cursor_lands_where_the_pane_has_it() {
    let acts = [
        Act::Output(b"abcdefghij"),
        Act::Output(b"k"),
        Act::Output(b"\x1b[?25l"),
        Act::Output(b"\x1b[?25h\x1b[4;1H1\r\n2\r\n3"),
        Act::Output(b"\x1b[2;3r\x1b[3;1H\nX"),
        Act::Output(b"\x1b[r\x1b[1;1H\x1bM"),
        Act::Output(b"\x1b[2S\x1b[T"),
        Act::Output(b"\x1b[3;5H"),
    ];
    round_trip("cursor", (10, 4), &acts, 0..acts.len());
}

#[test]
fn a_size_change_repaints_the_whole_screen() {
    let acts = [
        Act::Output("0123456789abcde\r\n中文 x".as_bytes()),
        Act::Resize(6, 4),
        Act::Resize(12, 6),
        Act::Resize(10, 2),
        Act::Resize(2, 3),
        Act::Resize(1, 3),
        Act::Resize(10, 4),
        Act::Output(b"\x1b[1;1HZ"),
    ];
    round_trip("resize", (10, 4), &acts, 0..acts.len());
}

#[test]
fn folded_frames_paint_as_the_frames_one_by_one() {
    let acts = [
        Act::Output(b"abc"),
        Act::Output("\r\n中文".as_bytes()),
        Act::Output(b"\x1b[1;1H\x1b[31mX\x1b[0m"),
        Act::Output(b"\x1b[HAAAAAABBBBBBCCCCCC"),
        Act::Output(b"\x1b[HDDDDDDEEEEEEFFFFFF"),
        Act::Output(b"\x1b[HGGGGGGHHHHHHIIIIII"),
        Act::Resize(5, 3),
        Act::Output(b"\x1b[2;1Hyy"),
        Act::Output(b"\x1b[HJJJJJKKKKKLLLLL"),
        Act::Output(b"\x1b[HMMMMMNNNNNOOOOO"),
        Act::Output(b"\x1b[HPPPPPQQQQQRRRRR"),
    ];
    round_trip("fold", (6, 3), &acts, 0..acts.len());
}

#[test]
fn the_cursor_style_reaches_the_host() {
    let acts = [
        Act::Output(b"\x1b[6 q"),
        Act::Output(b"\x1b[5 q"),
        Act::Output(b"\x1b[?12l"),
        Act::Output(b"\x1b[?25l\x1b[3 q"),
        Act::Output(b"\x1b[?25h"),
        Act::Output(b"\x1b[0 q"),
        Act::Output(b"\x1b[?12h"),
        Act::Output(b"\x1b[2 q"),
        Act::Output(b"\x1b[5 q\x1bc"),
        Act::Output(b"\x1b[ q"),
        Act::Output(b"\x1b[?12l"),
        Act::Output(b"\x1b[0 q"),
    ];
    round_trip("cursor style", (10, 4), &acts, 0..acts.len());
    let mut pane = LonePane::new(Size::new(10, 4), HISTORY);
    pane.feed(b"\x1b[6 q");
    assert_eq!(pane.frame().cursor.style.decscusr(), 6);
}

/// The host's own cursor may blink, so a program that asks for a steady one
/// must not look like a program that asked for nothing.
#[test]
fn a_blink_turned_off_reaches_the_host_and_is_undone_with_the_style() {
    let mut pane = LonePane::new(Size::new(10, 4), HISTORY);
    let mut painter = FramePainter::new();
    let steps: [(&[u8], &str); 5] = [
        (b"a", ""),
        (b"\x1b[?12l", "\x1b[?12l"),
        (b"\x1b[0 q", "\x1b[0 q"),
        (b"\x1b[?12h", "\x1b[?12h"),
        (b"\x1b[0 q", "\x1b[?12l\x1b[0 q"),
    ];
    for (output, expected) in steps {
        pane.feed(output);
        let frame = pane.frame();
        let place = format!("\x1b[1;{}H", frame.cursor.col + 1);
        let mut bytes = Vec::new();
        painter
            .paint(&mut bytes, &frame)
            .expect("writing to a Vec cannot fail");
        let written = String::from_utf8(bytes).expect("the painter writes UTF-8");
        assert!(
            written.ends_with(&format!("{place}{expected}\x1b[?25h\x1b[?2026l")),
            "{output:?}: {written:?}"
        );
    }
}

#[test]
fn captured_apps_paint_as_the_emulator_holds_them() {
    let apps: [(&str, &[u8]); 4] = [
        (
            "shell",
            include_bytes!("../../flummux-server/src/screen/golden/apps/shell.bin"),
        ),
        (
            "vim",
            include_bytes!("../../flummux-server/src/screen/golden/apps/vim.bin"),
        ),
        (
            "less",
            include_bytes!("../../flummux-server/src/screen/golden/apps/less.bin"),
        ),
        (
            "htop",
            include_bytes!("../../flummux-server/src/screen/golden/apps/htop.bin"),
        ),
    ];
    for (name, bytes) in apps {
        for chunk in [7, 61, bytes.len()] {
            let acts: Vec<Act<'_>> = bytes.chunks(chunk).map(Act::Output).collect();
            round_trip(
                &format!("{name}, {chunk}-byte reads"),
                (80, 24),
                &acts,
                [0, acts.len() / 2],
            );
        }
    }
}
