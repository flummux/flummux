//! Splits a command line into words: quotes, backslash escapes and the
//! reserved `;`, in the grammar of `docs/configuration.md`.

use std::iter::Peekable;
use std::str::Chars;

use super::parse::CommandLineError;

/// Where in a word the lexer is.
#[derive(Clone, Copy)]
enum State {
    /// Outside quotes.
    Bare,
    /// Inside single quotes, where every character is itself.
    Single,
    /// Inside double quotes, where a backslash escapes.
    Double,
}

/// The words of `line`.
///
/// # Errors
///
/// A quote left open, an invalid escape, or an unquoted `;`.
pub(super) fn words(line: &str) -> Result<Vec<String>, CommandLineError> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut state = State::Bare;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        let pushed = match (state, c) {
            (State::Bare, c) if c.is_whitespace() => {
                words.extend(word.take());
                continue;
            }
            (State::Bare, ';') => return Err(CommandLineError::Sequence),
            (State::Bare, '\'') => {
                state = State::Single;
                None
            }
            (State::Bare, '"') => {
                state = State::Double;
                None
            }
            (State::Single, '\'') | (State::Double, '"') => {
                state = State::Bare;
                None
            }
            (State::Bare | State::Double, '\\') => Some(escape(&mut chars)?),
            (_, c) => Some(c),
        };
        word.get_or_insert_with(String::new).extend(pushed);
    }
    if !matches!(state, State::Bare) {
        return Err(CommandLineError::UnterminatedQuote);
    }
    words.extend(word);
    Ok(words)
}

/// The character a backslash escape stands for, the backslash already taken.
///
/// A backslash before a blank or at the end stands for itself, and the blank
/// is left to separate words.
fn escape(chars: &mut Peekable<Chars<'_>>) -> Result<char, CommandLineError> {
    let Some(c) = chars.next_if(|c| !c.is_whitespace()) else {
        return Ok('\\');
    };
    let named = match c {
        'a' => '\u{7}',
        'b' => '\u{8}',
        'e' => '\u{1b}',
        'f' => '\u{c}',
        'n' => '\n',
        'r' => '\r',
        's' => ' ',
        't' => '\t',
        'v' => '\u{b}',
        '0'..='3' => return OCTAL.read(c, chars),
        '4'..='7' => return Err(CommandLineError::BadEscape(format!("\\{c}"))),
        'u' => return SHORT_UNICODE.read(c, chars),
        'U' => return LONG_UNICODE.read(c, chars),
        other => other,
    };
    Ok(named)
}

/// The shape of an escape that names a character by its number.
struct Numeric {
    /// Whether the character after the backslash is the first digit.
    leads: bool,
    /// How many digits the number has, exactly.
    digits: usize,
    /// The base the digits are in.
    radix: u32,
    /// The largest number allowed.
    max: u32,
}

/// `\ooo`: three octal digits, the first `0` to `3`, from `\001` to `\177`.
const OCTAL: Numeric = Numeric {
    leads: true,
    digits: 3,
    radix: 8,
    max: 0o177,
};

/// `\uXXXX`: four hex digits.
const SHORT_UNICODE: Numeric = Numeric {
    leads: false,
    digits: 4,
    radix: 16,
    max: u32::MAX,
};

/// `\UXXXXXXXX`: eight hex digits.
const LONG_UNICODE: Numeric = Numeric {
    leads: false,
    digits: 8,
    radix: 16,
    max: u32::MAX,
};

impl Numeric {
    /// The character of the escape that `first` begins, taking its digits
    /// from `chars`. NUL and numbers that are not characters are refused.
    fn read(&self, first: char, chars: &mut Peekable<Chars<'_>>) -> Result<char, CommandLineError> {
        let mut written = format!("\\{first}");
        let mut number = String::new();
        number.extend(self.leads.then_some(first));
        while number.len() < self.digits {
            let Some(c) = chars.next_if(char::is_ascii_alphanumeric) else {
                break;
            };
            written.push(c);
            number.push(c);
        }
        Some(number)
            .filter(|n| n.len() == self.digits && n.chars().all(|c| c.is_digit(self.radix)))
            .and_then(|n| u32::from_str_radix(&n, self.radix).ok())
            .filter(|value| (1..=self.max).contains(value))
            .and_then(char::from_u32)
            .ok_or(CommandLineError::BadEscape(written))
    }
}

/// The words of a command line a shell already split, as given, except that
/// a word ending in `\;` loses that backslash.
///
/// # Errors
///
/// A word ending in an unescaped `;`, which is reserved for command
/// sequences.
pub(super) fn argv_words(args: &[String]) -> Result<Vec<String>, CommandLineError> {
    args.iter()
        .map(|word| {
            if let Some(stem) = word.strip_suffix(r"\;") {
                Ok(format!("{stem};"))
            } else if word.ends_with(';') {
                Err(CommandLineError::Sequence)
            } else {
                Ok(word.clone())
            }
        })
        .collect()
}

/// `word` in double quotes, which [`words`] reads back as exactly `[word]`.
#[cfg(test)]
pub(super) fn quote(word: &str) -> String {
    let mut quoted = String::from('"');
    for c in word.chars() {
        if matches!(c, '\\' | '"') {
            quoted.push('\\');
        }
        quoted.push(c);
    }
    quoted.push('"');
    quoted
}

#[cfg(test)]
mod tests {
    use super::super::compat_tests::nested_line;
    use super::super::parse::{parse_args, parse_command};
    use super::*;

    fn strings(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| (*w).to_owned()).collect()
    }

    /// Asserts what `text` lexes to, alone and inside double quotes.
    fn assert_word(text: &str, expected: &Result<String, CommandLineError>) {
        let expected = expected.clone().map(|word| vec![word]);
        assert_eq!(words(text), expected, "{text:?}");
        let quoted = format!("\"{text}\"");
        assert_eq!(words(&quoted), expected, "{quoted:?}");
    }

    #[test]
    fn single_quotes_are_literal_and_double_quotes_escape() {
        assert_eq!(
            words(r#"'a\nb' "c\"d" "e'f" 'g"h'"#),
            Ok(strings(&[r"a\nb", "c\"d", "e'f", "g\"h"]))
        );
        assert_eq!(words(r#""it's \"done\"""#), Ok(strings(&["it's \"done\""])));
        assert_eq!(words(r"a\ b"), Ok(strings(&[r"a\", "b"])));
    }

    #[test]
    fn escapes_follow_tmux() {
        let table = [
            (r"\a", "\u{7}"),
            (r"\b", "\u{8}"),
            (r"\e", "\u{1b}"),
            (r"\f", "\u{c}"),
            (r"\n", "\n"),
            (r"\r", "\r"),
            (r"\s", " "),
            (r"\t", "\t"),
            (r"\v", "\u{b}"),
            (r"\101", "A"),
            (r"\001", "\u{1}"),
            (r"\177", "\u{7f}"),
            (r"\u00e9", "é"),
            (r"\u00e9x", "éx"),
            (r"\u00411", "A1"),
            (r"\U0001F600", "😀"),
            (r"\;", ";"),
            (r"\$", "$"),
            (r"\\", r"\"),
            (r"\'", "'"),
            (r#"\""#, "\""),
            (r"\x", "x"),
            (r"a\tb\101", "a\tbA"),
        ];
        for (text, word) in table {
            assert_word(text, &Ok(word.to_owned()));
        }
    }

    #[test]
    fn bad_escapes_are_errors_naming_them() {
        let table = [
            r"\4",
            r"\7",
            r"\08",
            r"\0",
            r"\000",
            r"\200",
            r"\377",
            r"\u12",
            r"\uZZZZ",
            r"\u0000",
            r"\uD800",
            r"\U00110000",
            r"\UFFFFFFFF",
        ];
        for escape in table {
            assert_word(escape, &Err(CommandLineError::BadEscape(escape.to_owned())));
        }
        for (line, escape) in [(r"x\u12 y", r"\u12"), (r"\u+123", r"\u")] {
            assert_eq!(
                words(line),
                Err(CommandLineError::BadEscape(escape.to_owned())),
                "{line:?}"
            );
        }
    }

    #[test]
    fn backslash_before_a_blank_or_the_end_is_a_backslash() {
        assert_eq!(
            words(r"send-keys C-\ C-n"),
            Ok(strings(&["send-keys", r"C-\", "C-n"]))
        );
        assert_eq!(words(r"send-keys C-\"), Ok(strings(&["send-keys", r"C-\"])));
        assert_eq!(
            words(r"send-keys C-\\"),
            Ok(strings(&["send-keys", r"C-\"]))
        );
        assert_eq!(words("\"a\\\tb\""), Ok(strings(&["a\\\tb"])));
        assert_eq!(words(r#""a\"#), Err(CommandLineError::UnterminatedQuote));
    }

    #[test]
    fn an_unquoted_semicolon_is_reserved() {
        for line in ["new-window ; kill-pane", "new-window;", "a;b", ";"] {
            assert_eq!(words(line), Err(CommandLineError::Sequence), "{line:?}");
        }
        assert_eq!(words(r#"a\; ';' ";""#), Ok(strings(&["a;", ";", ";"])));
    }

    #[test]
    fn argv_words_are_taken_as_the_shell_split_them() {
        let unchanged = strings(&["it's", "a \"b\"", r"c\nd", "e f", "", r"C-\", "a;b"]);
        assert_eq!(argv_words(&unchanged), Ok(unchanged.clone()));
        assert_eq!(argv_words(&strings(&[r"a\;"])), Ok(strings(&["a;"])));
        assert_eq!(
            argv_words(&strings(&["send-keys", r"\;", r"\\;"])),
            Ok(strings(&["send-keys", ";", r"\;"]))
        );
        for word in [";", "a;"] {
            assert_eq!(
                argv_words(&strings(&["send-keys", word])),
                Err(CommandLineError::Sequence),
                "{word:?}"
            );
        }
    }

    /// A deterministic stream of pseudo-random numbers (xorshift64).
    struct XorShift(u64);

    impl XorShift {
        /// A number below `n`.
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            usize::from(self.0.to_be_bytes()[0]) % n
        }
    }

    #[test]
    fn quote_round_trips_any_word() {
        let explicit = ["", "it's \"done\"", r"\", "a b", ";", "\n", "é"];
        for word in explicit {
            assert_eq!(words(&quote(word)), Ok(strings(&[word])), "{word:?}");
        }
        let alphabet = [
            ' ', '\t', '\n', '\'', '"', '\\', ';', '-', 'u', '0', 'a', 'é', '😀',
        ];
        let mut rng = XorShift(0x9E37_79B9_7F4A_7C15);
        for _ in 0..2_000 {
            let len = rng.below(13);
            let word: String = (0..len)
                .map(|_| alphabet[rng.below(alphabet.len())])
                .collect();
            assert_eq!(words(&quote(&word)), Ok(vec![word.clone()]), "{word:?}");
        }
    }

    /// Every string of up to `max_len` characters from `alphabet`.
    fn every_string(alphabet: &[char], max_len: u32) -> impl Iterator<Item = String> + '_ {
        (0..=max_len).flat_map(move |len| {
            (0..alphabet.len().pow(len)).map(move |mut index| {
                (0..len)
                    .map(|_| {
                        let c = alphabet[index % alphabet.len()];
                        index /= alphabet.len();
                        c
                    })
                    .collect()
            })
        })
    }

    /// Parses `text` in every position a hostile word can take.
    fn parse_everywhere(text: &str) {
        for prefix in ["", "send-keys ", "display-message ", "if-pane-command x "] {
            let _ = parse_command(&format!("{prefix}{text}"));
        }
        let _ = parse_args(&strings(&["send-keys", text]));
        let _ = parse_args(&strings(&["if-pane-command", "x", text]));
    }

    #[test]
    fn lexing_and_parsing_never_panic() {
        let alphabet = [
            ' ', '\'', '"', '\\', ';', '-', 'u', 'U', '0', '3', '7', 'a', 'é', '\n',
        ];
        for text in every_string(&alphabet, 4) {
            parse_everywhere(&text);
        }
        let huge = ["\\".repeat(10_000), "\"".repeat(10_000)];
        let short = [r"\U0010FFFF", r"\U", r"\u"].map(str::to_owned);
        for text in huge.iter().chain(&short) {
            parse_everywhere(text);
        }
        parse_everywhere(&nested_line(16));
    }
}
