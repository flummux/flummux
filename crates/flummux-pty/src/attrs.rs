//! A pane's terminal attributes, the same on every platform.

use std::os::fd::BorrowedFd;

use rustix::io::Errno;
use rustix::termios::{
    ControlModes, InputModes, LocalModes, OptionalActions, OutputModes, SpecialCodeIndex as V,
    speed, tcgetattr, tcsetattr,
};

use crate::ERASE;

/// `_POSIX_VDISABLE`: the value that turns a control character off.
#[cfg(target_os = "macos")]
pub const DISABLED: u8 = 0xff;
/// `_POSIX_VDISABLE`: the value that turns a control character off.
#[cfg(target_os = "linux")]
pub const DISABLED: u8 = 0;

/// The control character typed as Ctrl plus `letter`.
const fn ctrl(letter: u8) -> u8 {
    letter & 0x1f
}

/// Characters that raise a signal or end input.
const INTERRUPTING: [(V, u8); 4] = [
    (V::VINTR, ctrl(b'C')),
    (V::VQUIT, ctrl(b'\\')),
    (V::VSUSP, ctrl(b'Z')),
    (V::VEOF, ctrl(b'D')),
];

/// Characters that edit the line being typed.
const EDITING: [(V, u8); 5] = [
    (V::VERASE, ERASE),
    (V::VKILL, ctrl(b'U')),
    (V::VWERASE, ctrl(b'W')),
    (V::VREPRINT, ctrl(b'R')),
    (V::VLNEXT, ctrl(b'V')),
];

/// Flow control, the unused line terminators and the non-canonical read.
const OTHER: [(V, u8); 7] = [
    (V::VSTART, ctrl(b'Q')),
    (V::VSTOP, ctrl(b'S')),
    (V::VDISCARD, ctrl(b'O')),
    (V::VEOL, DISABLED),
    (V::VEOL2, DISABLED),
    (V::VMIN, 1),
    (V::VTIME, 0),
];

/// The control characters only this platform has.
#[cfg(target_os = "macos")]
const PLATFORM_CHARACTERS: [(V, u8); 2] = [(V::VDSUSP, ctrl(b'Y')), (V::VSTATUS, ctrl(b'T'))];
/// The control characters only this platform has.
#[cfg(target_os = "linux")]
const PLATFORM_CHARACTERS: [(V, u8); 1] = [(V::VSWTC, DISABLED)];

/// Puts the slave in cooked mode with the attributes in the table, whatever
/// the system's defaults were.
pub(crate) fn apply(slave: BorrowedFd<'_>) -> Result<(), Errno> {
    let mut termios = tcgetattr(slave)?;
    termios.input_modes = InputModes::ICRNL | InputModes::IXON | InputModes::IUTF8;
    termios.output_modes = OutputModes::OPOST | OutputModes::ONLCR;
    termios.local_modes = local_modes();
    // Assigned before the speed: on Linux the control modes carry it.
    termios.control_modes = ControlModes::CS8 | ControlModes::CREAD | ControlModes::HUPCL;
    termios.set_speed(speed::B38400)?;
    let characters = [&INTERRUPTING[..], &EDITING, &OTHER, &PLATFORM_CHARACTERS];
    for &(index, value) in characters.into_iter().flatten() {
        termios.special_codes[index] = value;
    }
    tcsetattr(slave, OptionalActions::Now, &termios)
}

fn local_modes() -> LocalModes {
    let echo = LocalModes::ECHO | LocalModes::ECHOE | LocalModes::ECHOK;
    let cooked = LocalModes::ISIG | LocalModes::ICANON | LocalModes::IEXTEN;
    cooked | echo | LocalModes::ECHOCTL | LocalModes::ECHOKE
}
