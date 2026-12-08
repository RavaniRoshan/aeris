use super::*;

fn t(s: &str) -> Result<Vec<Token>, Error> {
    tokenize(s, Limits::default())
}
fn text(s: &str) -> Token {
    Token::Text(s.into())
}

#[test]
fn text_and_tags() {
    assert_eq!(
        t("a<p class=x id=\"y\" hidden>b</p>").unwrap(),
        vec![
            text("a"),
            Token::StartTag {
                name: "p".into(),
                attrs: vec![
                    ("class".into(), "x".into()),
                    ("id".into(), "y".into()),
                    ("hidden".into(), "".into())
                ],
                self_closing: false
            },
            text("b"),
            Token::EndTag("p".into()),
        ]
    );
}
#[test]
fn case_folding_and_duplicate_attrs() {
    assert_eq!(
        t("<DIV A=1 a=2>").unwrap(),
        vec![Token::StartTag {
            name: "div".into(),
            attrs: vec![("a".into(), "1".into())],
            self_closing: false
        }]
    );
}
#[test]
fn self_closing_comment_doctype() {
    assert_eq!(
        t("<!DOCTYPE html><!-- hi --><br/>").unwrap(),
        vec![
            Token::Doctype {
                name: Some("html".into()),
                public_id: None,
                system_id: None,
                force_quirks: false
            },
            Token::Comment(" hi ".into()),
            Token::StartTag {
                name: "br".into(),
                attrs: vec![],
                self_closing: true
            }
        ]
    );
}
#[test]
fn malformed_input_recovers() {
    assert_eq!(t("a < b").unwrap(), vec![text("a < b")]);
    assert_eq!(t("<p").unwrap(), vec![]); // EOF in tag: dropped per spec
    assert_eq!(t("<!-- x").unwrap(), vec![Token::Comment(" x".into())]);
    assert_eq!(t("</>").unwrap(), vec![]);
    assert_eq!(t("<p a='x").unwrap(), vec![]);
}
fn st(name: &str) -> Token {
    Token::StartTag {
        name: name.into(),
        attrs: vec![],
        self_closing: false,
    }
}
fn et(name: &str) -> Token {
    Token::EndTag(name.into())
}
#[test]
fn named_character_references() {
    assert_eq!(t("a &amp; b &lt").unwrap(), vec![text("a & b <")]);
    assert_eq!(t("&notit;").unwrap(), vec![text("\u{ac}it;")]);
    assert_eq!(t("&notin;").unwrap(), vec![text("\u{2209}")]);
    assert_eq!(t("&zz; & &").unwrap(), vec![text("&zz; & &")]);
}
#[test]
fn numeric_character_references() {
    assert_eq!(
        t("&#65;&#x42;&#0;&#x110000;&#128;&#xD800;").unwrap(),
        vec![text("AB\u{FFFD}\u{FFFD}\u{20AC}\u{FFFD}")]
    );
    assert_eq!(t("&#;&#x;&#65").unwrap(), vec![text("&#;&#x;A")]);
    assert_eq!(
        t("&#99999999999999999999;").unwrap(),
        vec![text("\u{FFFD}")]
    );
}
#[test]
fn attribute_character_references() {
    let v = t("<a href=\"?a=1&copy=2&amp;x&copy\">").unwrap();
    assert_eq!(
        v,
        vec![Token::StartTag {
            name: "a".into(),
            attrs: vec![("href".into(), "?a=1&copy=2&x\u{a9}".into())],
            self_closing: false
        }]
    );
}
#[test]
fn rcdata_and_rawtext() {
    assert_eq!(
        t("<title>a<b>&amp;</title >").unwrap(),
        vec![st("title"), text("a<b>&"), et("title")]
    );
    assert_eq!(
        t("<style>a&amp;</style>").unwrap(),
        vec![st("style"), text("a&amp;"), et("style")]
    );
    assert_eq!(t("<textarea>").unwrap(), vec![st("textarea")]);
    assert_eq!(
        t("<xmp></xmpx></XMP>").unwrap(),
        vec![st("xmp"), text("</xmpx>"), et("xmp")]
    );
}
#[test]
fn script_data_and_escapes() {
    assert_eq!(
        t("<script>if(a<b)</scriptx></script>").unwrap(),
        vec![st("script"), text("if(a<b)</scriptx>"), et("script")]
    );
    assert_eq!(
        t("<script><!--<script></script>x</script>-->y</script>").unwrap(),
        vec![
            st("script"),
            text("<!--<script></script>x"),
            et("script"),
            text("-->y"),
            et("script")
        ]
    );
}
#[test]
fn plaintext_consumes_rest() {
    assert_eq!(
        t("<plaintext></plaintext>").unwrap(),
        vec![st("plaintext"), text("</plaintext>")]
    );
}
#[test]
fn limits() {
    let l = Limits {
        max_input: 4,
        ..Limits::default()
    };
    assert_eq!(tokenize("hello", l), Err(Error::LimitExceeded("input")));
    let l = Limits {
        max_tokens: 2,
        ..Limits::default()
    };
    assert_eq!(
        tokenize("<a><b><c>", l),
        Err(Error::LimitExceeded("tokens"))
    );
}
#[test]
fn never_panics_on_garbage() {
    let mut x: u32 = 12345;
    let alphabet: Vec<char> = "<>/!-=\"' ab\u{0}é&#;xs".chars().collect();
    for _ in 0..2000 {
        let mut s = String::new();
        for _ in 0..40 {
            x = x.wrapping_mul(1664525).wrapping_add(1013904223);
            s.push(alphabet[(x >> 16) as usize % alphabet.len()]);
        }
        let _ = t(&s);
    }
}
