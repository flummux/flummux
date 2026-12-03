//! The handler the parser drives: the terminal, with a limit on the combining
//! marks of every cell.
//!
//! `alacritty_terminal` 0.26.0 keeps every zero-width mark it is fed, and a
//! program can feed millions from a few bytes (`CSI 65535 b` repeats the
//! previous character, inside a synchronized update the bytes are even held
//! back and run later). Only the handler sees every character as it is
//! executed, whatever the byte stream looked like, so the limit is enforced
//! here, after each character: a cell never holds more than
//! [`MAX_ZEROWIDTH`] marks, not even for an instant between two reads.
//!
//! TODO: when `alacritty_terminal` releases its fix for unbounded per-cell
//! zero-width memory, pin it and drop this module and `convert::cap_zerowidth`.

use alacritty_terminal::event::EventListener;
use alacritty_terminal::index::{Column, Point};
use alacritty_terminal::term::Term;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::vte::ansi::{
    self, Attr, CharsetIndex, CursorShape, CursorStyle, Handler, Hyperlink, KeyboardModes,
    KeyboardModesApplyBehavior, PrivateMode, Rgb, StandardCharset,
};
use flummux_protocol::MAX_ZEROWIDTH;

use super::convert;

/// A terminal that trims combining marks as they arrive.
pub(super) struct Capped<'a, T: EventListener> {
    term: &'a mut Term<T>,
    /// The character of the last call, if it was an `input` that left the
    /// cursor and wrap state as they were. It then cannot have printed
    /// anything new, so another of it, with nothing in between, can only add
    /// the same mark to the same cell. Every other call forgets it.
    markish: Option<char>,
}

impl<'a, T: EventListener> Capped<'a, T> {
    /// Wraps `term` for one feed.
    pub(super) fn new(term: &'a mut Term<T>) -> Self {
        Self {
            term,
            markish: None,
        }
    }

    /// Where a zero-width character printed now would land: the cell before
    /// the cursor, or the cursor's own if a wrap is pending, and the cell
    /// before a spacer if that is a wide character's second half. This is
    /// the rule of `Term::input`, the only caller of `push_zerowidth`.
    fn mark_target(&self) -> Point {
        let grid = self.term.grid();
        let cursor = &grid.cursor;
        let mut column = cursor.point.column;
        if !cursor.input_needs_wrap {
            column = Column(column.saturating_sub(1));
        }
        if grid[cursor.point.line][column]
            .flags
            .contains(Flags::WIDE_CHAR_SPACER)
        {
            column = Column(column.saturating_sub(1));
        }
        Point::new(cursor.point.line, column)
    }

    fn marks_at(&self, at: Point) -> usize {
        self.term.grid()[at].zerowidth().map_or(0, <[char]>::len)
    }

    /// The cursor and whether the next character wraps first.
    fn cursor_state(&self) -> (Point, bool) {
        let cursor = &self.term.grid().cursor;
        (cursor.point, cursor.input_needs_wrap)
    }
}

/// Forwards each listed method to the terminal.
macro_rules! forward {
    ($($name:ident($($arg:ident: $ty:ty),*);)*) => {
        $(fn $name(&mut self, $($arg: $ty),*) {
            self.markish = None;
            Handler::$name(&mut *self.term, $($arg),*)
        })*
    };
}

impl<T: EventListener> Handler for Capped<'_, T> {
    fn input(&mut self, c: char) {
        let target = self.mark_target();
        if self.markish == Some(c) && self.marks_at(target) >= MAX_ZEROWIDTH {
            return;
        }
        let before = self.cursor_state();
        Handler::input(&mut *self.term, c);
        self.markish = (self.cursor_state() == before).then_some(c);
        convert::cap_zerowidth(&mut self.term.grid_mut()[target]);
    }

    forward! {
        decaln();
        goto(line: i32, col: usize);
        goto_line(line: i32);
        goto_col(col: usize);
        insert_blank(count: usize);
        move_up(lines: usize);
        move_down(lines: usize);
        move_forward(cols: usize);
        move_backward(cols: usize);
        identify_terminal(intermediate: Option<char>);
        report_keyboard_mode();
        push_keyboard_mode(mode: KeyboardModes);
        pop_keyboard_modes(to_pop: u16);
        set_keyboard_mode(mode: KeyboardModes, apply: KeyboardModesApplyBehavior);
        device_status(arg: usize);
        move_down_and_cr(lines: usize);
        move_up_and_cr(lines: usize);
        put_tab(count: u16);
        backspace();
        carriage_return();
        linefeed();
        bell();
        substitute();
        newline();
        set_horizontal_tabstop();
        scroll_up(lines: usize);
        scroll_down(lines: usize);
        insert_blank_lines(lines: usize);
        delete_lines(lines: usize);
        erase_chars(count: usize);
        delete_chars(count: usize);
        move_backward_tabs(count: u16);
        move_forward_tabs(count: u16);
        save_cursor_position();
        restore_cursor_position();
        clear_line(mode: ansi::LineClearMode);
        set_color(index: usize, color: Rgb);
        dynamic_color_sequence(prefix: String, index: usize, terminator: &str);
        reset_color(index: usize);
        clipboard_store(clipboard: u8, base64: &[u8]);
        clipboard_load(clipboard: u8, terminator: &str);
        clear_screen(mode: ansi::ClearMode);
        clear_tabs(mode: ansi::TabulationClearMode);
        reset_state();
        reverse_index();
        set_hyperlink(hyperlink: Option<Hyperlink>);
        terminal_attribute(attr: Attr);
        set_private_mode(mode: PrivateMode);
        unset_private_mode(mode: PrivateMode);
        report_private_mode(mode: PrivateMode);
        set_mode(mode: ansi::Mode);
        unset_mode(mode: ansi::Mode);
        report_mode(mode: ansi::Mode);
        set_scrolling_region(top: usize, bottom: Option<usize>);
        set_keypad_application_mode();
        unset_keypad_application_mode();
        configure_charset(index: CharsetIndex, charset: StandardCharset);
        set_active_charset(index: CharsetIndex);
        set_cursor_style(style: Option<CursorStyle>);
        set_cursor_shape(shape: CursorShape);
        set_title(title: Option<String>);
        push_title();
        pop_title();
        text_area_size_pixels();
        text_area_size_chars();
    }
}
