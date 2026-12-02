use super::*;

/// The expected glyph for each neighbour combination, indexed by the bits
/// up=8, down=4, left=2, right=1. A cell with no neighbours is vertical for
/// a left/right separator.
fn expected(lines: BorderLines) -> &'static str {
    match lines {
        BorderLines::Single => "│───│┌┐┬│└┘┴│├┤┼",
        BorderLines::Double => "║═══║╔╗╦║╚╝╩║╠╣╬",
        BorderLines::Heavy => "┃━━━┃┏┓┳┃┗┛┻┃┣┫╋",
        BorderLines::Simple => "|---|+++|+++|+++",
    }
}

#[test]
fn every_junction_in_every_line_set() {
    for lines in [
        BorderLines::Single,
        BorderLines::Double,
        BorderLines::Heavy,
        BorderLines::Simple,
    ] {
        for (bits, want) in expected(lines).chars().enumerate() {
            let on = |bit: usize| bits & bit != 0;
            let near = Neighbours::NONE
                .with(Neighbours::UP, on(8))
                .with(Neighbours::DOWN, on(4))
                .with(Neighbours::LEFT, on(2))
                .with(Neighbours::RIGHT, on(1));
            let got = glyph(lines, near, Axis::LeftRight);
            assert_eq!(got, want, "{lines:?} bits {bits:04b}");
        }
    }
}

#[test]
fn an_isolated_cell_follows_its_axis() {
    let isolated = |lines, axis| glyph(lines, Neighbours::NONE, axis);
    assert_eq!(isolated(BorderLines::Single, Axis::TopBottom), '─');
    assert_eq!(isolated(BorderLines::Double, Axis::LeftRight), '║');
    assert_eq!(isolated(BorderLines::Simple, Axis::TopBottom), '-');
}
