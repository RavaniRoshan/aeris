use super::*;

#[test]
fn parses_rules_and_declarations() {
    let s = parse_stylesheet("p, .a > b#c { color: red; margin: 0 4px !important } /* c */ div{}");
    assert_eq!(s.rules.len(), 2);
    let r = &s.rules[0];
    assert_eq!(r.selectors.len(), 2);
    assert_eq!(r.declarations.len(), 2);
    assert_eq!(r.declarations[0].name, "color");
    assert_eq!(
        r.declarations[0].value,
        vec![ComponentValue::Ident("red".into())]
    );
    assert!(!r.declarations[0].important);
    assert!(r.declarations[1].important);
    assert_eq!(
        r.declarations[1].value,
        vec![
            ComponentValue::Number(0.0),
            ComponentValue::Dimension(4.0, "px".into())
        ]
    );
}

#[test]
fn specificity() {
    let s = parse_stylesheet("* {} p {} .a.b {} #x p.y:hover {} a[href] b {}");
    let sp: Vec<_> = s
        .rules
        .iter()
        .map(|r| r.selectors[0].specificity())
        .collect();
    assert_eq!(
        sp,
        vec![(0, 0, 0), (0, 0, 1), (0, 2, 0), (1, 2, 1), (0, 1, 2)]
    );
}

#[test]
fn invalid_declarations_and_rules_are_dropped() {
    let s = parse_stylesheet(
        "p { color red; ; width: 3px } p] { x: y } q { a: b } @media screen { p { color: blue } }",
    );
    assert_eq!(s.rules.len(), 3);
    assert_eq!(s.rules[0].declarations.len(), 1);
    assert_eq!(s.rules[0].declarations[0].name, "width");
    assert_eq!(s.rules[1].declarations[0].name, "a");
    assert_eq!(s.rules[2].media, vec!["screen".to_string()]);
    assert!(s.unsupported.is_empty());
}

#[test]
fn unsupported_selectors_drop_rule() {
    let s = parse_stylesheet(
        "p:nth-child(2n+1) { color: red } p::before { color: red } p:hover::selection { } a|b {} p:has(a) {}",
    );
    assert_eq!(s.rules.len(), 2);
    assert_eq!(s.rules[1].selectors[0].pseudo, Some(PseudoElement::Before));
    assert!(matches!(
        s.rules[0].selectors[0].compounds[0][1],
        Simple::Nth {
            a: 2,
            b: 1,
            last: false,
            of_type: false
        }
    ));
    assert_eq!(s.unsupported.len(), 3, "{:?}", s.unsupported);
}

#[test]
fn media_queries_and_imports() {
    let s = parse_stylesheet("@charset \"utf-8\"; @import url(\"a.css\") print; @import 'b.css'; @media (min-width: 500px) and (max-width: 900px) { @media print { p {} } q {} }");
    assert_eq!(
        s.imports,
        vec![
            ("a.css".into(), "print".into()),
            ("b.css".into(), "".into())
        ]
    );
    assert_eq!(s.rules.len(), 2);
    assert!(media_matches(&s.rules[1].media[0], 800.0, 600.0));
    assert!(!media_matches(&s.rules[0].media[1], 800.0, 600.0));
    assert!(media_matches("not print", 800.0, 600.0));
    assert!(!media_matches("(max-width: 100px), print", 800.0, 600.0));
    assert!(media_matches(
        "all and (orientation: landscape)",
        800.0,
        600.0
    ));
}

#[test]
fn tokenizer_edge_cases() {
    let t = tokenize("#fff 1.5em -2 50% url(x) \"s\\\"q\" rgb(1,2,3)");
    assert_eq!(
        t,
        vec![
            Tok::Hash("fff".into()),
            Tok::Ws,
            Tok::Dimension(1.5, "em".into()),
            Tok::Ws,
            Tok::Number(-2.0),
            Tok::Ws,
            Tok::Percentage(50.0),
            Tok::Ws,
            Tok::Url("x".into()),
            Tok::Ws,
            Tok::Str("s\"q".into()),
            Tok::Ws,
            Tok::Function("rgb".into()),
            Tok::Number(1.0),
            Tok::Comma,
            Tok::Number(2.0),
            Tok::Comma,
            Tok::Number(3.0),
            Tok::Close(')'),
        ]
    );
}

#[test]
fn style_attribute() {
    let d = parse_declarations("color: blue; bogus; font-size: 2em");
    assert_eq!(d.len(), 2);
}

#[test]
fn never_panics() {
    let alphabet: Vec<char> = "{}()[];:,.#@!\"'\\/*- a1%\u{0}".chars().collect();
    let mut x: u32 = 7;
    for _ in 0..3000 {
        let mut s = String::new();
        for _ in 0..30 {
            x = x.wrapping_mul(1103515245).wrapping_add(12345);
            s.push(alphabet[(x >> 16) as usize % alphabet.len()]);
        }
        let _ = parse_stylesheet(&s);
    }
}
