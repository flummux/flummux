//! Tests of what a question makes of its text, its keys and its pastes.

use super::*;
use crate::floating::Layer;
use crate::floating::tests::ESCAPE;

pub(crate) const UP: Key = named(KeyCode::Arrow(Direction::Up));
pub(crate) const DOWN: Key = named(KeyCode::Arrow(Direction::Down));
const ENTER: Key = named(KeyCode::Char('\r'));

/// The key `code` with nothing held.
const fn named(code: KeyCode) -> Key {
    Key {
        code,
        mods: Mods {
            ctrl: false,
            meta: false,
            shift: false,
        },
    }
}

/// `Which one?` with an option for each of `labels`.
pub(crate) fn asks(labels: &[&str]) -> QuestionText {
    let options = labels.iter().map(|&label| Choice {
        label: label.to_owned(),
        description: None,
    });
    QuestionText {
        title: None,
        text: "Which one?".to_owned(),
        options: options.collect(),
        multiple: false,
        allow_text: false,
    }
}

/// `Which one?` with the options `red`, `green` and `blue`, `multiple` and
/// `allow_text` as given.
pub(crate) fn colours(multiple: bool, allow_text: bool) -> QuestionText {
    QuestionText {
        multiple,
        allow_text,
        ..asks(&["red", "green", "blue"])
    }
}

/// The box in which `agent 0 claude` asks `text`.
pub(crate) fn question_box(text: &QuestionText) -> Float {
    let asker = Asker::new("agent 0", "claude", None);
    Float::question(asker, Question::new(text).expect("within limits"), 7, None)
}

/// The answer of `chosen` and `text`.
pub(crate) fn answer(chosen: &[u8], text: Option<&str>) -> Answer {
    Answer {
        chosen: chosen.to_vec(),
        text: text.map(str::to_owned),
    }
}

fn question(text: &QuestionText) -> Question {
    Question::new(text).expect("within limits")
}

/// Presses each character of `keys`, and returns what the last one did.
fn press(question: &mut Question, keys: &str) -> Pressed {
    let pressed = keys
        .chars()
        .map(|c| question.press(named(KeyCode::Char(c))));
    pressed.last().expect("a key")
}

/// What was typed into `question`.
fn typed(question: &Question) -> &str {
    question.entry.as_ref().expect("a text row").text()
}

#[test]
fn nothing_is_highlighted_at_first() {
    assert_eq!(question(&colours(false, true)).highlighted(), None);
}

#[test]
fn up_down_j_and_k_move_and_go_round() {
    let mut q = question(&colours(false, false));
    for (key, at) in [
        (DOWN, 0),
        (named(KeyCode::Char('j')), 1),
        (DOWN, 2),
        (DOWN, 0),
        (UP, 2),
        (named(KeyCode::Char('k')), 1),
    ] {
        assert_eq!(q.press(key), Pressed::Redraw);
        assert_eq!(q.highlighted(), Some(at), "{key}");
    }
    let mut q = question(&colours(false, false));
    q.press(UP);
    assert_eq!(q.highlighted(), Some(2), "up from nothing");
}

#[test]
fn one_to_nine_highlight_an_option() {
    let mut q = question(&asks(&["x"; 9]));
    for n in 1..=9 {
        assert_eq!(press(&mut q, &n.to_string()), Pressed::Redraw);
        assert_eq!(q.highlighted(), Some(n - 1));
    }
    let mut one = question(&asks(&["only"]));
    for key in ["2", "9", "0"] {
        assert_eq!(press(&mut one, key), Pressed::Ignored, "{key}");
        assert_eq!(one.highlighted(), None);
    }
}

#[test]
fn digits_and_space_toggle_when_several_are_allowed() {
    let mut q = question(&colours(true, false));
    assert_eq!(press(&mut q, " "), Pressed::Ignored, "nothing highlighted");
    press(&mut q, "31");
    assert_eq!(press(&mut q, "\r"), Pressed::Submit(answer(&[0, 2], None)));
    press(&mut q, "1");
    assert_eq!(q.highlighted(), Some(0), "a toggled option is in view");
    q.press(DOWN);
    press(&mut q, " ");
    assert_eq!(press(&mut q, "\r"), Pressed::Submit(answer(&[1, 2], None)));
}

#[test]
fn space_does_nothing_when_one_is_allowed() {
    let mut q = question(&colours(false, false));
    press(&mut q, "2");
    assert_eq!(press(&mut q, " "), Pressed::Ignored);
}

#[test]
fn escape_c_c_and_c_g_dismiss() {
    for key in [
        ESCAPE,
        named(KeyCode::Char('\x03')),
        named(KeyCode::Char('\x07')),
    ] {
        assert_eq!(question(&asks(&["a"])).press(key), Pressed::Dismiss);
        assert_eq!(question(&asks(&[])).press(key), Pressed::Dismiss, "text");
    }
}

#[test]
fn enter_with_nothing_highlighted_does_nothing() {
    let mut q = question(&colours(false, true));
    assert_eq!(q.press(ENTER), Pressed::Ignored);
}

#[test]
fn a_digit_highlights_and_enter_answers() {
    let mut q = question(&colours(false, false));
    press(&mut q, "2");
    assert_eq!(q.press(ENTER), Pressed::Submit(answer(&[1], None)));
}

#[test]
fn an_answer_is_never_empty() {
    let mut several = question(&colours(true, true));
    press(&mut several, "22");
    assert_eq!(several.press(ENTER), Pressed::Ignored, "toggled off again");
    several.press(UP);
    several.press(UP);
    assert_eq!(press(&mut several, "  \r"), Pressed::Ignored, "only spaces");
    let mut text = question(&asks(&[]));
    assert_eq!(press(&mut text, " \u{3000}\r"), Pressed::Ignored);
    assert_eq!(
        press(&mut text, "a\r"),
        Pressed::Submit(answer(&[], Some(" \u{3000}a")))
    );
}

#[test]
fn one_answer_is_the_highlighted_option_or_the_text_never_both() {
    let mut q = question(&colours(false, true));
    q.press(UP);
    press(&mut q, "pink");
    assert_eq!(q.press(ENTER), Pressed::Submit(answer(&[], Some("pink"))));
    q.press(UP);
    assert_eq!(q.press(ENTER), Pressed::Submit(answer(&[2], None)));
    q.press(DOWN);
    assert_eq!(typed(&q), "pink", "the text stays");
}

#[test]
fn several_answers_can_have_text_too() {
    let mut q = question(&colours(true, true));
    press(&mut q, "1");
    q.press(UP);
    press(&mut q, "2 pinks");
    let both = Pressed::Submit(answer(&[0], Some("2 pinks")));
    assert_eq!(q.press(ENTER), both);
    q.press(UP);
    assert_eq!(q.press(ENTER), both, "whichever row is highlighted");
}

#[test]
fn on_the_text_row_letters_digits_and_space_are_text_and_up_and_down_leave_it() {
    for multiple in [false, true] {
        let mut q = question(&colours(multiple, true));
        q.press(UP);
        assert!(q.is_typing());
        press(&mut q, "jk 19x\x7f");
        assert_eq!(typed(&q), "jk 19");
        q.press(UP);
        assert_eq!(q.highlighted(), Some(2));
        q.press(DOWN);
        q.press(DOWN);
        assert_eq!(q.highlighted(), Some(0));
        assert_eq!(typed(&q), "jk 19");
    }
}

#[test]
fn a_question_with_no_options_is_the_text_row_highlighted_from_the_start() {
    let mut q = question(&asks(&[]));
    assert!(q.is_typing());
    for key in [UP, DOWN] {
        q.press(key);
        assert!(q.is_typing());
    }
    press(&mut q, "7 dwarves");
    assert_eq!(
        q.press(ENTER),
        Pressed::Submit(answer(&[], Some("7 dwarves")))
    );
}

#[test]
fn page_keys_scroll_on_every_row_and_other_keys_do_nothing() {
    let meta_x = Key {
        code: KeyCode::Char('x'),
        mods: Mods::META,
    };
    for text in [asks(&["a"]), asks(&[])] {
        let mut q = question(&text);
        assert_eq!(q.press(named(KeyCode::PageUp)), Pressed::Scroll(-1));
        assert_eq!(q.press(named(KeyCode::PageDown)), Pressed::Scroll(1));
        for key in [named(KeyCode::F(1)), named(KeyCode::Home), meta_x] {
            assert_eq!(q.press(key), Pressed::Ignored, "{key}");
        }
    }
}

#[test]
fn the_text_row_holds_4096_bytes() {
    let mut q = question(&asks(&[]));
    assert!(q.paste(&"é".repeat(3000).into_bytes()));
    assert_eq!(typed(&q).len(), 4096);
    assert_eq!(press(&mut q, "x"), Pressed::Ignored);
}

#[test]
fn marks_that_would_not_show_are_not_taken() {
    let mark = "\u{301}";
    let full = format!("e{}", mark.repeat(MAX_ZEROWIDTH));
    let over = format!("{mark}{full}{mark}{mark}x{mark}");
    let kept = format!("{full}x{mark}");
    let paste = format!("\x1b[200~{over}\x1b[201~");
    assert_eq!(pasted(&[paste.as_bytes()]), kept);
    assert_eq!(
        pasted(&[&paste.as_bytes()[..20], &paste.as_bytes()[20..]]),
        kept
    );
    let mut q = question(&asks(&[]));
    press(&mut q, &over);
    assert_eq!(typed(&q), kept);
    assert_eq!(press(&mut question(&asks(&[])), mark), Pressed::Ignored);
}

#[test]
fn marks_past_those_the_cell_of_an_emoji_shows_are_not_taken() {
    let mark = "\u{301}";
    for emoji in ["👍🏽", "🇫🇷", "❤\u{fe0f}"] {
        let joined = emoji.chars().count() - 1;
        let kept = format!("世{emoji}{}", mark.repeat(MAX_ZEROWIDTH - joined));
        let over = format!("{kept}{mark}{mark}");
        assert_eq!(pasted(&[over.as_bytes()]), kept);
        let mut q = question(&asks(&[]));
        press(&mut q, &over);
        assert_eq!(typed(&q), kept);
        press(&mut q, &format!("\x7f{mark}{mark}"));
        assert_eq!(typed(&q), kept, "there is room again");
        assert!(Question::new(&asks(&[&kept])).is_ok());
        assert_eq!(Question::new(&asks(&[&over])), Err(TooLong));
    }
}

#[test]
fn backspace_takes_the_last_character_of_an_emoji_as_in_a_name() {
    for (emoji, left) in [("🇫🇷", "🇫"), ("👍🏽", "👍"), ("👨\u{200d}👩", "👨")]
    {
        let mut q = question(&asks(&[]));
        press(&mut q, &format!("{emoji}\x7f"));
        let mut name = LineEntry::new("", MAX_ENTRY_BYTES);
        name.type_bytes(format!("{emoji}\x7f").as_bytes());
        assert_eq!((typed(&q), name.text()), (left, left));
    }
}

/// The text row of a question with only that after a paste that arrives as
/// `parts`.
fn pasted(parts: &[&[u8]]) -> String {
    let mut q = question(&asks(&[]));
    for part in parts {
        q.paste(part);
    }
    typed(&q).to_owned()
}

#[test]
fn a_paste_drops_its_brackets_and_makes_line_breaks_spaces() {
    assert_eq!(pasted(&[b"\x1b[200~a\nb\x1b[201~"]), "a b");
    assert_eq!(pasted(&[b"\x1b[200~a\r\nb\rc\td\x1b[201~"]), "a b c d");
    assert_eq!(pasted(&[b"\x1b[200~a\n\x1b[201~"]), "a ");
    let hidden = "\x1b[200~a\u{202e}\x07b\x1b[201~";
    assert_eq!(pasted(&[hidden.as_bytes()]), "ab");
}

#[test]
fn a_paste_is_the_same_however_its_reads_split_it() {
    let whole = "\x1b[200~né\r\n世 x\x1b[201~".as_bytes();
    for at in b"\x1b[200~".len()..whole.len() {
        let (one, two) = whole.split_at(at);
        assert_eq!(pasted(&[one, two]), "né 世 x", "split at {at}");
    }
}

#[test]
fn a_paste_goes_nowhere_with_an_option_highlighted() {
    let mut q = question(&colours(false, true));
    let paste = b"\x1b[200~blue\x1b[201~";
    assert!(!q.paste(paste), "nothing highlighted");
    press(&mut q, "1");
    assert!(!q.paste(paste));
    q.press(UP);
    assert_eq!(typed(&q), "");
    assert!(q.paste(paste));
    assert_eq!(typed(&q), "blue");
}

#[test]
fn text_over_a_limit_is_refused_whole() {
    let label = |n: usize| asks(&[&"é".repeat(n)]);
    let description = |n: usize| {
        let mut text = asks(&["a"]);
        text.options[0].description = Some("é".repeat(n));
        text
    };
    let title = |n: usize| QuestionText {
        title: Some("é".repeat(n)),
        ..asks(&[])
    };
    let body = |n: usize| QuestionText {
        text: "é".repeat(n),
        ..asks(&[])
    };
    let limits: [(&dyn Fn(usize) -> QuestionText, usize); 5] = [
        (&title, 64),
        (&body, 2000),
        (&label, 100),
        (&description, 500),
        (&|n| asks(&vec!["x"; n]), 9),
    ];
    for (at, (text, limit)) in limits.into_iter().enumerate() {
        assert!(Question::new(&text(limit)).is_ok(), "{at}");
        assert_eq!(Question::new(&text(limit + 1)), Err(TooLong), "{at}");
    }
}

#[test]
fn more_marks_than_a_cell_shows_are_over_the_limit() {
    let marked = |n: usize| asks(&[&format!("e{}", "\u{301}".repeat(n))]);
    assert!(Question::new(&marked(MAX_ZEROWIDTH)).is_ok());
    assert_eq!(Question::new(&marked(MAX_ZEROWIDTH + 1)), Err(TooLong));
}

#[test]
fn hidden_characters_are_marked_and_only_a_body_has_line_breaks() {
    let q = question(&QuestionText {
        title: Some("a\nb".to_owned()),
        text: "c\nd\u{202e}\x1b\n\u{301}e".to_owned(),
        options: vec![Choice {
            label: "f\n2. g".to_owned(),
            description: Some("h\n\u{200b}".to_owned()),
        }],
        ..asks(&[])
    });
    assert_eq!(q.title.as_deref(), Some("a\u{FFFD}b"));
    assert_eq!(
        q.text, "c\nd\u{FFFD}\u{FFFD}\n\u{FFFD}e",
        "a mark with nothing before it on its line is marked too"
    );
    assert_eq!(q.choices[0].label, "f\u{FFFD}2. g");
    assert_eq!(q.choices[0].description.as_deref(), Some("h\n\u{FFFD}"));
}

/// The title of the box in which `agent 0`, called `name`, asks from
/// `place`, in `cols` columns.
fn title(name: &str, place: Option<&str>, cols: usize) -> String {
    Asker::new("agent 0", name, place).title(cols)
}

#[test]
fn the_title_says_who_asks_and_from_where() {
    let place = Some("work:1.2");
    assert_eq!(title("claude", None, 80), "agent 0 claude asks");
    assert_eq!(
        title("claude", place, 80),
        "agent 0 claude in work:1.2 asks"
    );
    assert_eq!(title("", place, 80), "agent 0 in work:1.2 asks");
    assert_eq!(title("", None, 80), "agent 0 asks");
    assert_eq!(
        title("cl\naude", Some("w\u{202e}k:1.2"), 80),
        "agent 0 cl\u{FFFD}aude in w\u{FFFD}k:1.2 asks"
    );
}

#[test]
fn a_title_too_long_gives_up_the_name_before_the_place() {
    let place = Some("work:1.2");
    let long = "claude the very long name";
    assert_eq!(title(long, place, 31), "agent 0 claud… in work:1.2 asks");
    assert_eq!(title(long, place, 27), "agent 0 c… in work:1.2 asks");
    for cols in 24..27 {
        assert_eq!(title(long, place, cols), "agent 0 in work:1.2 asks");
    }
    assert_eq!(title("世界", place, 28), "agent 0 世… in work:1.2 asks");
    assert_eq!(title("世界", place, 27), "agent 0 in work:1.2 asks");
    assert_eq!(title(long, None, 20), "agent 0 claude… asks");
}

#[test]
fn a_title_never_cuts_an_emoji_in_two() {
    for emoji in ["🇫🇷", "👍🏽"] {
        let name = emoji.repeat(3);
        let whole = format!("agent 0 {name} asks");
        assert_eq!(title(&name, None, 19), whole);
        assert_eq!(
            title(&name, None, 18),
            format!("agent 0 {emoji}{emoji}… asks")
        );
        assert_eq!(title(&name, None, 17), format!("agent 0 {emoji}… asks"));
    }
    let family = "👨\u{200d}👩";
    assert_eq!(title(family, None, 18), "agent 0 👨\u{FFFD}👩 asks");
    assert_eq!(title(family, None, 17), "agent 0 👨\u{FFFD}… asks");
}

#[test]
fn a_title_cut_at_its_end_says_so() {
    let place = Some("work:1.23");
    for (cols, cut) in [
        (25, "agent 0 in work:1.23 asks"),
        (24, "agent 0 in work:1.23 as…"),
        (19, "agent 0 in work:1.…"),
        (8, "agent 0…"),
    ] {
        assert_eq!(title("claude", place, cols), cut);
    }
}

#[test]
fn a_name_that_imitates_a_place_goes_before_the_true_one() {
    let imitates = "claude in other:1.1";
    let place = Some("work:1.2");
    assert_eq!(
        title(imitates, place, 80),
        "agent 0 claude in other:1.1 in work:1.2 asks"
    );
    assert_eq!(
        title(imitates, place, 36),
        "agent 0 claude in … in work:1.2 asks"
    );
    assert_eq!(title(imitates, place, 24), "agent 0 in work:1.2 asks");
}

#[test]
fn a_question_s_box_takes_every_key_and_the_mouse_and_scrolls() {
    let float = question_box(&asks(&["a"]));
    assert_eq!(float.keys, KeyRule::Every);
    assert_eq!((float.size, float.mouse), (BoxSize::Fit, true));
    assert_eq!(
        (float.layer, float.opener),
        (Layer::Question, Opener::Question(7))
    );
}

#[test]
fn a_guard_lets_a_key_through_only_after_a_pause() {
    let t0 = Instant::now();
    let ms = |n| t0 + Duration::from_millis(n);
    let mut quiet = QuietGuard::new(t0);
    for (at, acts) in [
        (300, false),
        (700, false),
        (1100, false),
        (1600, true),
        (1610, true),
    ] {
        assert_eq!(quiet.lets(ms(at)), acts, "{at} ms");
    }
    let mut quiet = QuietGuard::new(ms(400));
    assert!(!quiet.lets(ms(0)), "typed before the box was up");
    assert!(!quiet.lets(ms(600)), "which does not shorten the pause");
    let quiet = QuietGuard::new(t0);
    assert!(!quiet.has_passed(ms(499)) && quiet.has_passed(ms(500)));
}
