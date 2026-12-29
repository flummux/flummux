//! X51: with nothing saved a restore goes home, wherever lines moved.

use crate::testing::{rows, term};
use crate::{Size, Terminal};

/// A terminal of `sizes[0]` fed `before`, resized to each later size, then
/// told to restore the cursor and fed `after`.
fn restored(sizes: &[(u16, u16)], before: &str, after: &str) -> Terminal {
    let mut t = term(sizes[0].0, sizes[0].1, before.as_bytes());
    for &(cols, rows) in &sizes[1..] {
        t.resize(Size::new(cols, rows));
    }
    t.feed(format!("\x1b8{after}").as_bytes());
    t
}

/// X51: alacritty moves the home of a restore with the lines.
#[test]
fn x51_with_nothing_saved_a_restore_goes_home_after_lines_moved() {
    let t = restored(&[(10, 3), (10, 4)], "r0\r\nr1\r\nr2\r\nr3", "x");
    assert_eq!(rows(&t), ["x0", "r1", "r2", "r3"]);
    let t = restored(&[(5, 3), (10, 3)], "h1\r\nh2\r\nabcdefg\r\n$", "x");
    assert_eq!(rows(&t), ["x2", "abcdefg", "$"]);
}
