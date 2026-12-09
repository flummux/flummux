//! What each piece of the parsed byte stream does to the emulator.

use vte::Params;

use crate::terminal::Emulator;
use crate::{charset, clipboard, cursor, edit, modes, print, rename, reply, sgr, title};

const BEL: u8 = 0x07;
const BS: u8 = 0x08;
const HT: u8 = 0x09;
const LF: u8 = 0x0a;
const VT: u8 = 0x0b;
const FF: u8 = 0x0c;
const CR: u8 = 0x0d;

/// The most intermediate bytes a sequence may have and still be acted on.
const MAX_INTERMEDIATES: usize = 2;

/// The emulator, for the length of one
/// [`vte::Parser::advance_until_terminated`].
pub(crate) struct Performer<'a> {
    pub(crate) emu: &'a mut Emulator,
    /// The count of cells written at which the parser stops.
    pub(crate) limit: u64,
}

impl vte::Perform for Performer<'_> {
    fn terminated(&self) -> bool {
        self.emu.cells_written >= self.limit
    }

    fn print(&mut self, c: char) {
        if rename::collect(self.emu, c) {
            return;
        }
        self.emu.preceding = Some(c);
        print::input(self.emu, c);
    }

    fn execute(&mut self, byte: u8) {
        if rename::control(self.emu, byte) {
            return;
        }
        match byte {
            BEL => self.emu.bells = self.emu.bells.wrapping_add(1),
            BS => cursor::backspace(self.emu),
            HT => cursor::tab(self.emu),
            LF | VT | FF => edit::linefeed(self.emu),
            CR => cursor::carriage_return(self.emu),
            _ => charset::control(self.emu, byte),
        }
    }

    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], ignore: bool, action: char) {
        rename::end(self.emu);
        if ignore || intermediates.len() > MAX_INTERMEDIATES {
            return;
        }
        let emu = &mut *self.emu;
        if action == 'c' {
            reply::device_attributes(emu, params, intermediates.first().copied());
            return;
        }
        match (intermediates, action) {
            ([], _) => csi(emu, params, action),
            ([b'?'], _) => private(emu, params, action),
            ([b'$'], 'p') => modes::report_ansi(emu, param(params, 0, 0)),
            ([b'?', b'$'], 'p') => modes::report_private(emu, param(params, 0, 0)),
            ([b' '], 'q') => modes::cursor_style(emu, param(params, 0, 0)),
            _ => {}
        }
    }

    fn osc_dispatch(&mut self, params: &[&[u8]], _bell_terminated: bool) {
        rename::end(self.emu);
        title::osc(self.emu, params);
        clipboard::osc(self.emu, params);
    }

    fn hook(&mut self, _params: &Params, _intermediates: &[u8], _ignore: bool, _action: char) {
        rename::end(self.emu);
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], _ignore: bool, byte: u8) {
        let emu = &mut *self.emu;
        rename::end(emu);
        match (intermediates, byte) {
            ([], b'k') => rename::start(emu),
            ([], b'H') => cursor::set_tab_stop(emu),
            ([], b'D') => edit::linefeed(emu),
            ([], b'E') => {
                edit::linefeed(emu);
                cursor::carriage_return(emu);
            }
            ([], b'M') => edit::reverse_index(emu),
            ([], b'Z') => reply::identify(emu),
            ([], b'c') => emu.reset(),
            ([], b'=') => emu.modes.app_keypad = true,
            ([], b'>') => emu.modes.app_keypad = false,
            ([], b'7') => cursor::save(emu),
            ([], b'8') => cursor::restore(emu),
            ([b'#'], b'8') => edit::align_test(emu),
            ([slot], _) => charset::designate(emu, *slot, byte),
            _ => {}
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
            cursor::goto_origin(emu, usize::from(count - 1), usize::from(col - 1));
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
        'h' => modes::set_ansi(emu, params, true),
        'l' => modes::set_ansi(emu, params, false),
        'r' => {
            let bottom = usize::from(param(params, 1, 0));
            edit::set_region(emu, usize::from(count), (bottom != 0).then_some(bottom));
        }
        'S' => edit::scroll_up(emu, count),
        'T' => edit::scroll_down(emu, count),
        'm' => sgr::apply(params, &mut emu.pen),
        'n' => reply::device_status(emu, param(params, 0, 0)),
        't' => reply::window_operation(emu, param(params, 0, 1)),
        's' => cursor::save(emu),
        'u' => cursor::restore(emu),
        _ => {}
    }
}

/// Acts on a control sequence marked private with `?`.
fn private(emu: &mut Emulator, params: &Params, action: char) {
    match action {
        'h' => modes::set_private(emu, params, true),
        'l' => modes::set_private(emu, params, false),
        _ => {}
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
