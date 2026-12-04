//! What the terminal writes back to the program: status and attribute
//! reports, and the answer to the window size query.

use vte::Params;

use crate::terminal::Emulator;

/// The device status report that says the terminal is working.
const STATUS_OK: &str = "\x1b[0n";
/// Primary device attributes: a VT102 with the advanced video option.
const PRIMARY_ATTRIBUTES: &str = "\x1b[?6c";
/// Secondary device attributes: the terminal type, its firmware version and
/// the ROM cartridge number. The version is the one `alacritty_terminal`
/// 0.26.0 reports, kept so replies stay byte for byte what they were.
const SECONDARY_ATTRIBUTES: &str = "\x1b[>0;2600;1c";

/// The device status request that asks whether the terminal is working.
const DEVICE_STATUS: u16 = 5;
/// The device status request that asks for the cursor position.
const CURSOR_POSITION: u16 = 6;
/// The window operation that asks for the size in characters.
const TEXT_AREA_CHARS: u16 = 18;

/// Queues `text` to be written back to the program.
pub(crate) fn send(emu: &mut Emulator, text: &str) {
    emu.replies.extend_from_slice(text.as_bytes());
}

/// DSR: answers 5 with the all-clear and 6 with the cursor's row and column
/// counted from 1 on the screen, whatever origin mode says. Other requests
/// get no answer.
pub(crate) fn device_status(emu: &mut Emulator, request: u16) {
    match request {
        DEVICE_STATUS => send(emu, STATUS_OK),
        CURSOR_POSITION => {
            let (row, col) = (emu.cursor.row + 1, emu.cursor.col + 1);
            send(emu, &format!("\x1b[{row};{col}R"));
        }
        _ => {}
    }
}

/// DA: answers `CSI c` with the primary attributes and `CSI > c` with the
/// secondary ones, when the request's first parameter is 0 or absent. Any
/// other mark gets no answer.
pub(crate) fn device_attributes(emu: &mut Emulator, params: &Params, mark: Option<u8>) {
    let first = params.iter().next().and_then(|p| p.first()).copied();
    if first.is_some_and(|p| p != 0) {
        return;
    }
    match mark {
        None => send(emu, PRIMARY_ATTRIBUTES),
        Some(b'>') => send(emu, SECONDARY_ATTRIBUTES),
        Some(_) => {}
    }
}

/// ESC Z: the same as `CSI c`.
pub(crate) fn identify(emu: &mut Emulator) {
    send(emu, PRIMARY_ATTRIBUTES);
}

/// XTWINOPS: answers the size in characters. Every other window operation,
/// the size in pixels and the title stack included, is ignored.
pub(crate) fn window_operation(emu: &mut Emulator, operation: u16) {
    if operation == TEXT_AREA_CHARS {
        let size = emu.size();
        send(emu, &format!("\x1b[8;{};{}t", size.rows, size.cols));
    }
}

#[cfg(test)]
mod tests;
