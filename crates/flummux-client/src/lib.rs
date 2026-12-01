//! Terminal front end: paints server frames onto the host terminal and
//! restores the terminal on every exit path.
#![forbid(unsafe_code)]

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "first consumed by the attach loop in Task 12")
)]
mod paint;
#[expect(dead_code, reason = "first consumed by the attach loop in Task 12")]
mod terminal;
