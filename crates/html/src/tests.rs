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
                attrs: vec![("class".into(), "x".into()), ("id".into(), "y".into()), ("hidden".into(), "".into())],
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
        vec![Token::StartTag { name: "div".into(), attrs: vec![("a".into(), "1".into())], self_closing: false }]
    );
}
#[test]
fn self_closing_comment_doctype() {
    assert_eq!(
        t("<!DOCTYPE html><!-- hi --><br/>").unwrap(),
        vec![
            Token::Doctype("html".into()),
            Token::Comment(" hi ".into()),
            Token::StartTag { name: "br".into(), attrs: vec![], self_closing: true }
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
#[test]
fn entities_are_explicitly_unsupported() {
    assert_eq!(t("a &amp; b"), Err(Error::Unsupported("character references")));
}
#[test]
fn raw_text_elements_unsupported() {
    assert_eq!(t("<script>x</script>"), Err(Error::Unsupported("script/style/textarea/title raw text states")));
}
#[test]
fn limits() {
    let l = Limits { max_input: 4, ..Limits::default() };
    assert_eq!(tokenize("hello", l), Err(Error::LimitExceeded("input")));
    let l = Limits { max_tokens: 2, ..Limits::default() };
    assert_eq!(tokenize("<a><b><c>", l), Err(Error::LimitExceeded("tokens")));
}
#[test]
fn never_panics_on_garbage() {
    let mut x: u32 = 12345;
    let alphabet: Vec<char> = "<>/!-=\"' ab\u{0}é&".chars().collect();
    for _ in 0..2000 {
        let mut s = String::new();
        for _ in 0..40 {
            x = x.wrapping_mul(1664525).wrapping_add(1013904223);
            s.push(alphabet[(x >> 16) as usize % alphabet.len()]);
        }
        let _ = t(&s);
    }
}
