use super::*;

fn style(fg: Color, bg: Color, attrs: Attrs) -> BorderStyle {
    BorderStyle { fg, bg, attrs }
}

#[test]
fn parses_tmux_styles() {
    let plain = BorderStyle::PLAIN;
    let fg = |fg| BorderStyle { fg, ..plain };
    assert_eq!(parse_style("fg=green"), Ok(fg(Color::Indexed(2))));
    assert_eq!(
        parse_style("fg=colour238,bg=#1e1e2e,bold"),
        Ok(style(
            Color::Indexed(238),
            Color::Rgb(0x1e, 0x1e, 0x2e),
            Attrs::BOLD
        ))
    );
    assert_eq!(
        parse_style("fg=brightred dim"),
        Ok(style(Color::Indexed(9), Color::Default, Attrs::DIM))
    );
    assert_eq!(parse_style("default"), Ok(plain));
    assert_eq!(parse_style("bold,none"), Ok(plain));
    assert_eq!(parse_style("fg=color7"), Ok(fg(Color::Indexed(7))));
    assert_eq!(parse_style("fg=red, bold , default"), Ok(plain));
    assert_eq!(parse_style(""), Ok(plain));
}

#[test]
fn every_attribute_word_sets_its_attribute() {
    let all = "bold dim italics underscore blink reverse hidden strikethrough";
    let parsed = parse_style(all).unwrap().attrs;
    for (name, attr) in ATTRIBUTE_WORDS {
        assert!(parsed.contains(attr), "{name}");
    }
}

#[test]
fn colour_names_map_to_the_palette() {
    for (index, name) in COLOUR_NAMES.iter().enumerate() {
        let index = u8::try_from(index).unwrap();
        assert_eq!(parse_colour(name), Ok(Color::Indexed(index)));
        assert_eq!(
            parse_colour(&format!("bright{name}")),
            Ok(Color::Indexed(index + 8))
        );
    }
    assert_eq!(parse_colour("default"), Ok(Color::Default));
    assert_eq!(parse_colour("colour255"), Ok(Color::Indexed(255)));
}

#[test]
fn style_errors() {
    assert_eq!(
        parse_style("fg=grene"),
        Err("unknown colour \"grene\"".into())
    );
    assert_eq!(parse_style("blod"), Err("unknown style \"blod\"".into()));
    let number = parse_style("fg=colour256").unwrap_err();
    assert!(
        number.contains("colour number") && number.contains("256"),
        "{number}"
    );
    let hex = parse_style("fg=#12345").unwrap_err();
    assert!(hex.contains("#12345") && hex.contains("#rrggbb"), "{hex}");
    assert!(parse_colour("#12345g").is_err());
    assert!(parse_colour("#é23456").is_err());
    assert!(parse_colour("colour").is_err());
}

#[test]
fn the_default_look_is_todays_look() {
    let look = Look::default();
    assert_eq!(look.border, BorderStyle::PLAIN);
    assert_eq!(look.active_border.fg, Color::Indexed(2));
    assert_eq!(look.lines, BorderLines::Single);
    assert_eq!(look.pulse.highlight, Color::Indexed(3));
    assert!(look.pulse.colour && look.pulse.brightness);
}
