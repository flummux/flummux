use super::*;

fn parse(name: &str) -> Key {
    name.parse()
        .unwrap_or_else(|err| panic!("{name:?} should parse: {err}"))
}

#[test]
fn names_round_trip() {
    let names = [
        "a", "%", "C-a", "C-Space", "M-x", "Up", "C-Up", "M-S-Left", "Home", "End", "PPage",
        "NPage", "IC", "DC", "F1", "F12", "BTab", "Space", "Enter", "Tab", "BSpace", "é",
    ];
    for name in names {
        assert_eq!(parse(name).to_string(), name);
    }
}

#[test]
fn aliases_are_the_same_key() {
    let pairs = [
        ("C-m", "Enter"),
        ("C-i", "Tab"),
        ("PageUp", "PPage"),
        ("PageDown", "NPage"),
        ("Insert", "IC"),
        ("Delete", "DC"),
        ("S-M-Up", "M-S-Up"),
        ("C-A", "C-a"),
        ("C-M-Up", "M-C-Up"),
    ];
    for (alias, name) in pairs {
        assert_eq!(parse(alias), parse(name), "{alias} and {name}");
    }
}

#[test]
fn modifiers_print_in_canonical_order() {
    assert_eq!(parse("S-M-C-Up").to_string(), "C-M-S-Up");
}

#[test]
fn bad_names_are_errors() {
    let names = [
        "", "Ctl-a", "F13", "F0", "F01", "C-%", "Escape", "\x1b", "S-a", "ab", "C-", "M-", "C-C-a",
        "C-Enter", "S-Space",
    ];
    for name in names {
        assert_eq!(
            name.parse::<Key>(),
            Err(KeyNameError(name.to_owned())),
            "{name:?}"
        );
    }
}

#[test]
fn error_names_the_key() {
    let err = "Ctl-a".parse::<Key>().unwrap_err();
    assert_eq!(err.to_string(), r#"unknown key "Ctl-a""#);
}

#[test]
fn control_characters_have_their_names() {
    assert_eq!(parse("C-Space").code, KeyCode::Char('\0'));
    assert_eq!(parse("Enter").code, KeyCode::Char('\r'));
    assert_eq!(parse("Tab").code, KeyCode::Char('\t'));
    assert_eq!(parse("BSpace").code, KeyCode::Char('\x7f'));
    assert_eq!(parse("C-b").code, KeyCode::Char('\x02'));
    assert!(!parse("C-b").mods.ctrl);
}

#[test]
fn single_byte() {
    assert_eq!(parse("C-b").single_byte(), Some(0x02));
    assert_eq!(parse("`").single_byte(), Some(b'`'));
    assert_eq!(parse("Enter").single_byte(), Some(b'\r'));
    assert_eq!(parse("Up").single_byte(), None);
    assert_eq!(parse("M-a").single_byte(), None);
    assert_eq!(parse("é").single_byte(), None);
}
