//! Showing a desktop notification through the host terminal.

use flummux_protocol::NotificationSequence;

/// The escape sequence that has the host terminal show `title` and `text` as
/// a desktop notification. Control characters are dropped, and in OSC 9 and
/// OSC 777, where terminals divide or drop a text at a `;`, each becomes a
/// `,`. `id` ties the two parts of an OSC 99 together, so no other
/// notification of the terminal may have it.
pub(crate) fn notification(
    sequence: NotificationSequence,
    title: &str,
    text: &str,
    id: &str,
) -> String {
    let [title, text] = [title, text].map(|part| part.replace(char::is_control, ""));
    let [plain_title, plain_text] = [&title, &text].map(|part| part.replace(';', ","));
    match sequence {
        NotificationSequence::Osc9 => format!("\x1b]9;{plain_title}: {plain_text}\x1b\\"),
        NotificationSequence::Osc99 => {
            format!("\x1b]99;i={id}:d=0;{title}\x1b\\\x1b]99;i={id}:p=body;{text}\x1b\\")
        }
        NotificationSequence::Osc777 => {
            format!("\x1b]777;notify;{plain_title};{plain_text}\x1b\\")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use NotificationSequence::{Osc9, Osc99, Osc777};

    #[test]
    fn each_sequence_has_its_form() {
        for (sequence, written) in [
            (Osc9, "\x1b]9;Title: text\x1b\\"),
            (
                Osc99,
                "\x1b]99;i=n-1:d=0;Title\x1b\\\x1b]99;i=n-1:p=body;text\x1b\\",
            ),
            (Osc777, "\x1b]777;notify;Title;text\x1b\\"),
        ] {
            assert_eq!(notification(sequence, "Title", "text", "n-1"), written);
        }
    }

    #[test]
    fn nothing_in_a_text_ends_or_divides_the_sequence() {
        let (title, text) = ("a;b\x07", "c;d\x1b\\\u{9c}\n");
        for (sequence, written) in [
            (Osc9, "\x1b]9;a,b: c,d\\\x1b\\"),
            (
                Osc99,
                "\x1b]99;i=n:d=0;a;b\x1b\\\x1b]99;i=n:p=body;c;d\\\x1b\\",
            ),
            (Osc777, "\x1b]777;notify;a,b;c,d\\\x1b\\"),
        ] {
            assert_eq!(notification(sequence, title, text, "n"), written);
        }
    }
}
