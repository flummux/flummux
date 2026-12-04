//! What each piece of the parsed byte stream does to the emulator.

use vte::Params;

use crate::terminal::Emulator;
use crate::{cursor, edit, print};

const BS: u8 = 0x08;
const HT: u8 = 0x09;
const LF: u8 = 0x0a;
const VT: u8 = 0x0b;
const FF: u8 = 0x0c;
const CR: u8 = 0x0d;

/// Insert mode (IRM), set and reset with `CSI 4 h` and `CSI 4 l`.
const INSERT_MODE: u16 = 4;

/// The most intermediate bytes a sequence may have and still be acted on.
const MAX_INTERMEDIATES: usize = 2;

/// The emulator, for the length of one [`vte::Parser::advance`].
pub(crate) struct Performer<'a> {
    pub(crate) emu: &'a mut Emulator,
}

impl vte::Perform for Performer<'_> {
    fn print(&mut self, c: char) {
        self.emu.preceding = Some(c);
        print::input(self.emu, c);
    }

    fn execute(&mut self, byte: u8) {
        match byte {
            BS => cursor::backspace(self.emu),
            HT => cursor::tab(self.emu),
            LF | VT | FF => edit::linefeed(self.emu),
            CR => cursor::carriage_return(self.emu),
            _ => {}
        }
    }

    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], ignore: bool, action: char) {
        if ignore || intermediates.len() > MAX_INTERMEDIATES {
            return;
        }
        if intermediates.is_empty() {
            csi(self.emu, params, action);
        }
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], _ignore: bool, byte: u8) {
        if let ([], b'H') = (intermediates, byte) {
            cursor::set_tab_stop(self.emu);
        }
    }
}

/// Acts on a control sequence with no intermediate bytes.
fn csi(emu: &mut Emulator, params: &Params, action: char) {
    let count = param(params, 0, 1);
    match action {
        '@' => edit::insert_blank(emu, count),
        'A' => cursor::up(emu, count),
        'B' | 'e' => cursor::down(emu, count),
        'C' | 'a' => cursor::forward(emu, count),
        'D' => cursor::backward(emu, count),
        'E' => cursor::next_line(emu, count),
        'F' => cursor::previous_line(emu, count),
        'G' | '`' => cursor::to_col(emu, count - 1),
        'H' | 'f' => {
            let col = param(params, 1, 1);
            cursor::goto(emu, usize::from(count - 1), usize::from(col - 1));
        }
        'd' => cursor::to_row(emu, count - 1),
        'I' => cursor::forward_tabs(emu, count),
        'Z' => cursor::backward_tabs(emu, count),
        'g' => cursor::clear_tab_stops(emu, param(params, 0, 0)),
        'J' => edit::clear_screen(emu, param(params, 0, 0)),
        'K' => edit::clear_line(emu, param(params, 0, 0)),
        'L' => edit::insert_lines(emu, count),
        'M' => edit::delete_lines(emu, count),
        'P' => edit::delete_chars(emu, count),
        'X' => edit::erase_chars(emu, count),
        'b' => print::repeat(emu, count),
        'h' => set_modes(emu, params, true),
        'l' => set_modes(emu, params, false),
        _ => {}
    }
}

/// SM and RM: sets or resets each listed mode. Insert mode is the only one
/// that changes anything; line feed mode (20) leaves line feeds as they are.
fn set_modes(emu: &mut Emulator, params: &Params, on: bool) {
    for mode in params.iter().filter_map(|p| p.first()) {
        if *mode == INSERT_MODE {
            emu.insert = on;
        }
    }
}

/// The first value of parameter `index`, or `default` if it is missing or
/// 0.
fn param(params: &Params, index: usize, default: u16) -> u16 {
    params
        .iter()
        .nth(index)
        .and_then(|p| p.first().copied())
        .filter(|&value| value != 0)
        .unwrap_or(default)
}
