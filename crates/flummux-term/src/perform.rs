//! What each piece of the parsed byte stream does to the emulator.

use crate::terminal::Emulator;
use crate::{cursor, edit, print};

const BS: u8 = 0x08;
const HT: u8 = 0x09;
const LF: u8 = 0x0a;
const VT: u8 = 0x0b;
const FF: u8 = 0x0c;
const CR: u8 = 0x0d;

/// The emulator, for the length of one [`vte::Parser::advance`].
pub(crate) struct Performer<'a> {
    pub(crate) emu: &'a mut Emulator,
}

impl vte::Perform for Performer<'_> {
    fn print(&mut self, c: char) {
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
}
