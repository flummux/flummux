//! Feeding a program's output within a budget of cells written.

use super::Terminal;
use crate::perform::Performer;
use crate::{rename, utf8};

const ESC: u8 = 0x1b;

/// The most bytes the parser is handed at once. vte prints a run of text up
/// to the next escape as one step, and in insert mode each character moves
/// the rest of its row, so a feed could not stop inside a long run without
/// this cap.
const STEP_BYTES: usize = 1024;

/// What one [`Terminal::feed_within`] did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Fed {
    /// How many bytes of the input were taken. The rest is for the next
    /// call.
    pub consumed: usize,
    /// The bytes the terminal answers with, to be written back to the
    /// program.
    pub replies: Vec<u8>,
}

impl Terminal {
    /// Applies a program's output until a budget of work is spent.
    ///
    /// The terminal works in steps: one escape sequence, or a run of up to
    /// 1 KiB of text and the C0 controls within it, up to the next ESC. Each
    /// is charged the cells it writes, and a reset (RIS) a screen. The feed
    /// stops after the step that brings the cells written in this call to
    /// `budget`; a budget of 0 acts as 1, so a feed always takes a step.
    ///
    /// `consumed` is at most `bytes.len()`. The caller passes
    /// `bytes[consumed..]`, followed by later output, to the next call. A
    /// stop inside a sequence keeps the parser's place in it. Bytes that
    /// end inside a character count as consumed and are held until the
    /// next call completes it. `consumed` is 0 only when the step that
    /// finished a character held from the previous call spent the whole
    /// budget; the next call then always gets further.
    pub fn feed_within(&mut self, bytes: &[u8], budget: usize) -> Fed {
        let held = std::mem::take(&mut self.held);
        let joined;
        let input = if held.is_empty() {
            bytes
        } else {
            joined = [held.as_slice(), bytes].concat();
            &joined
        };
        let ready = input.len() - utf8::incomplete_tail(input);
        let taken = self.advance_within(&input[..ready], budget);
        let consumed = if taken == ready {
            self.held.extend_from_slice(&input[ready..]);
            bytes.len()
        } else {
            self.held.extend_from_slice(&held[taken.min(held.len())..]);
            taken.saturating_sub(held.len())
        };
        Fed {
            consumed,
            replies: std::mem::take(&mut self.emu.replies),
        }
    }

    /// Hands `ready`, which does not end inside a character, to the parser
    /// in pieces of at most [`STEP_BYTES`] cut at character boundaries,
    /// until the step that writes `budget` cells. Returns the bytes taken.
    fn advance_within(&mut self, ready: &[u8], budget: usize) -> usize {
        let budget = u64::try_from(budget.max(1)).unwrap_or(u64::MAX);
        let limit = self.emu.cells_written.saturating_add(budget);
        let mut taken = 0;
        while taken < ready.len() && self.emu.cells_written < limit {
            let mut end = ready.len().min(taken + STEP_BYTES);
            if end < ready.len() {
                end -= utf8::incomplete_tail(&ready[taken..end]);
            }
            let naming = self.emu.naming.is_some();
            if let Some(cut) = name_cut(&ready[taken..end], naming) {
                end = taken + cut;
            }
            let performer = &mut Performer {
                emu: &mut self.emu,
                limit,
            };
            taken += self
                .parser
                .advance_until_terminated(performer, &ready[taken..end]);
            if taken < end {
                break;
            }
            if ready[end - 1] == ESC {
                rename::end(&mut self.emu);
            }
        }
        taken
    }
}

/// Where a step over `step` must stop so that an `ESC k` name string ends
/// at the next ESC byte: vte calls nothing for the start of a sequence, and
/// nothing at all for one it ignores, such as `ESC [ 1 $ 2 m`, so the
/// string must be ended between the parser's steps. While a string is open
/// (`naming`), the step ends just after its first ESC; while none is, just
/// after the first `k` that may open one: a `k` after an ESC, or at the
/// start of the step, whose ESC may have ended the step before, with only
/// bytes that leave vte in its escape state between them.
fn name_cut(step: &[u8], naming: bool) -> Option<usize> {
    if naming {
        return step.iter().position(|&byte| byte == ESC).map(|at| at + 1);
    }
    let mut after_esc = true;
    for (at, &byte) in step.iter().enumerate() {
        match byte {
            ESC => after_esc = true,
            b'k' if after_esc => return Some(at + 1),
            _ => after_esc &= keeps_escape(byte),
        }
    }
    None
}

/// Whether vte stays in its escape state over `byte` after an ESC: it
/// executes the C0 controls but CAN and SUB, and ignores DEL and bytes above
/// it, so a `k` after them still dispatches `ESC k`.
fn keeps_escape(byte: u8) -> bool {
    !matches!(byte, 0x18 | 0x1a | 0x20..=0x7e)
}

#[cfg(test)]
mod tests {
    use crate::testing::{CONFIG, at, term, text};
    use crate::{Size, Terminal};

    #[test]
    fn a_feed_stops_after_the_step_that_spends_its_budget() {
        let input = b"a\x1b[2b\x1b[3b";
        let mut t = term(10, 2, b"");
        let fed = t.feed_within(input, 3);
        assert_eq!(fed.consumed, 5);
        assert_eq!(text(&t, 0), "aaa");
        let fed = t.feed_within(&input[5..], 3);
        assert_eq!(fed.consumed, 4);
        assert_eq!(text(&t, 0), "aaaaaa");
    }

    #[test]
    fn a_stop_inside_a_sequence_keeps_the_parser_state() {
        let mut t = term(10, 2, b"");
        assert_eq!(t.feed_within(b"a\x1b[", usize::MAX).consumed, 3);
        t.feed(b"4b");
        assert_eq!(text(&t, 0), "aaaaa");

        let input = b"a\x1b[2b\x1b[";
        let mut t = term(10, 2, b"");
        let fed = t.feed_within(input, 1);
        assert_eq!(fed.consumed, 2);
        assert_eq!(text(&t, 0), "a");
        feed_in_pieces(&mut t, &[&input[fed.consumed..]], 1);
        assert_eq!(text(&t, 0), "aaa");
        assert_eq!(at(&t), (0, 3));
    }

    #[test]
    fn a_feed_with_no_budget_still_takes_a_step() {
        let mut t = term(10, 2, b"");
        assert_eq!(t.feed_within(b"ab", 0).consumed, 2);
        assert_eq!(text(&t, 0), "ab");
    }

    #[test]
    fn a_long_run_of_plain_text_stops_at_a_character_boundary() {
        let input = "中".repeat(2000);
        let mut t = term(500, 4, b"\x1b[4h");
        let consumed = t.feed_within(input.as_bytes(), 1).consumed;
        assert!(0 < consumed && consumed < 6000, "consumed {consumed}");
        assert_eq!(consumed % 3, 0);
    }

    #[test]
    fn a_clear_into_history_costs_a_screen() {
        assert_eq!(term(80, 24, b"\x1bc").emu.cells_written, 80 * 24);
        assert_eq!(term(80, 24, b"\x1b[H\x1b[J").emu.cells_written, 80 * 24);
    }

    /// Feeds each of `inputs` in calls of `budget`, the rest of one call
    /// first in the next, and returns the replies.
    fn feed_in_pieces(t: &mut Terminal, inputs: &[&[u8]], budget: usize) -> Vec<u8> {
        let mut replies = Vec::new();
        for input in inputs {
            let mut rest = *input;
            let mut stalled = false;
            while !rest.is_empty() {
                let fed = t.feed_within(rest, budget);
                assert!(
                    fed.consumed > 0 || !stalled,
                    "two calls in a row took nothing of {rest:?}"
                );
                stalled = fed.consumed == 0;
                replies.extend(fed.replies);
                rest = &rest[fed.consumed..];
            }
        }
        replies
    }

    /// Asserts that `pieces` shows and reports what `whole` does.
    fn assert_same(whole: &Terminal, pieces: &Terminal, case: &[&[u8]]) {
        for row in 0..whole.size().rows {
            assert_eq!(
                whole.view_row(row),
                pieces.view_row(row),
                "{case:?} row {row}"
            );
        }
        assert_eq!(whole.cursor(), pieces.cursor(), "{case:?}");
        assert_eq!(whole.modes(), pieces.modes(), "{case:?}");
        assert_eq!(whole.sync_open(), pieces.sync_open(), "{case:?}");
        assert_eq!(whole.sync_epoch(), pieces.sync_epoch(), "{case:?}");
        assert_eq!(
            whole.scroll_position(),
            pieces.scroll_position(),
            "{case:?}"
        );
    }

    #[test]
    fn budgeted_pieces_give_the_same_terminal_as_one_feed() {
        let insert = format!("\x1b[4h{}", "中x".repeat(500));
        let cases: [&[&[u8]]; 9] = [
            &[b"a\x1b[H\x1b[65535b"],
            &[insert.as_bytes()],
            &[b"a\xe4\xb8", b"\xadb"],
            &[b"x\x1b[6nx\x1b[6n"],
            &[b"\x1b[?2026hab\x1b[?2026l"],
            &[b"\x1b]0;caf\xc3", b"\xa9\x07x"],
            &[b"a\xffb"],
            &[b"\x1bcxy"],
            &[b"\x1b[3gx\x1bHy"],
        ];
        for case in cases {
            let mut whole = Terminal::new(Size::new(20, 4), CONFIG);
            let replies: Vec<u8> = case.iter().flat_map(|input| whole.feed(input)).collect();
            let mut pieces = Terminal::new(Size::new(20, 4), CONFIG);
            assert_eq!(replies, feed_in_pieces(&mut pieces, case, 1), "{case:?}");
            assert_same(&whole, &pieces, case);
        }
    }
}
