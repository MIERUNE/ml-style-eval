use ml_style_vm::color::parse_css_color;

#[test]
fn shorthand_and_full_hex_decode_the_same_bytes() {
    for digit in 0..16 {
        let byte = digit * 17;
        let short = format!("#{digit:X}bc{digit:x}");
        let full = format!("#{byte:02x}bbcc{byte:02X}");
        let expected = [byte, 187, 204, byte].map(|v| f64::from(v) / 255.);
        assert_eq!(parse_css_color(&short), Some(expected));
        assert_eq!(parse_css_color(&full), Some(expected));
    }
    assert_eq!(parse_css_color("#Fa0"), parse_css_color("#ffaa00ff"));
}

#[test]
fn both_legacy_and_space_separated_colors_support_alpha() {
    for input in ["RGB(255 0 0 / 25%)", " rgba(100%, 0%,0%,.25) ", "hsla(360deg,100%,50%,25%)", "hsl(0 100% 50%/.25)"] {
        assert_eq!(parse_css_color(input), Some([1., 0., 0., 0.25]), "{input}");
    }
    assert_eq!(parse_css_color("oklch(70% 25% .5turn / none)"), parse_css_color("oklch(.7 .1 180 / 0)"));
    assert_eq!(parse_css_color("color(display-p3 none 0 1 / 120%)").unwrap()[3], 1.);
}

#[test]
fn rejects_mixed_separators_bad_units_and_extra_fields() {
    for input in [
        "#+ab",
        "#12345",
        "#00é",
        "rgb(1 2,3)",
        "rgb(1,2,3 / .1)",
        "rgb(1 2 3 .5)",
        "rgb(1 2 3/)",
        "rgb(1 2% 3)",
        "rgb(10%% 20% 30%)",
        "rgba(1,2,3,4,5)",
        "hsl(5% 20% 30%)",
        "oklab(1. .1 .2)",
        "oklch(0 0 4%)",
        "oklch(0 0 nonedeg)",
        "color(display-p3 1 2 3 / 0 0)",
        "oklab(0 0 0 / 1e999)",
    ] {
        assert!(parse_css_color(input).is_none(), "{input}");
    }
}

#[test]
fn named_colors_match_maplibre_rgba_bytes() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!("compatibility/named-colors.json")).unwrap();
    let colors = fixture["colors"].as_object().unwrap();
    assert_eq!(colors.len(), 149); // CSS Color 4 keywords plus transparent.
    for (name, rgba) in colors {
        let bytes: [u8; 4] = serde_json::from_value(rgba.clone()).unwrap();
        let expected = bytes.map(|channel| f64::from(channel) / 255.);
        let mixed = format!("  {}{}\t", name[..1].to_uppercase(), &name[1..]);
        for input in [name, &mixed] {
            assert_eq!(parse_css_color(input), Some(expected), "{input}");
        }
        assert_eq!(parse_css_color(&format!("{name}x")), None, "{name}");
    }
}

#[test]
fn css_functions_follow_javascript_whitespace() {
    for space in ['\u{a0}', '\u{3000}', '\u{feff}', '\u{b}', '\u{2028}'] {
        for input in [format!("rgb(255{space}0 0 /{space}25%)"), format!("hsla(0,{space}100%,50%{space},.25)")] {
            assert_eq!(parse_css_color(&input), Some([1., 0., 0., 0.25]), "{input:?}");
        }
    }
    assert!(parse_css_color("rgb(255\u{85}0 0)").is_none());
}

#[test]
fn transparent_black_compares_by_color_not_construction_path() {
    use ml_style_vm::color::Color;
    let black = Color::TRANSPARENT;
    assert_eq!(Color::parse("transparent"), Some(black));
    assert_eq!(Color::parse("rgba(0,0,0,0)"), Some(black));
    assert_eq!(Color::new(0., 0., 0., 0.), black);
    // Premultiplication hides these differences, but interpolation observes them.
    assert_ne!(Color::new(1., 0., 0., 0.), black);
    assert_ne!(Color::new(-0.1, 0., 0., 0.), black);
    assert_ne!(Color::new(1.1, 0., 0., 1.), Color::new(1., 0., 0., 1.));
}
