use super::*;

fn snap(s: &str) -> String {
    parse(s, aeris_html::Limits::default()).unwrap().snapshot()
}

#[test]
fn implied_html_head_body() {
    assert_eq!(
        snap("hi"),
        "#document\n  <html>\n    <head>\n    <body>\n      \"hi\"\n"
    );
}
#[test]
fn doctype_and_nesting() {
    assert_eq!(
        snap("<!DOCTYPE html><p id=a>x<b>y</b></p>"),
        "#document\n  <!DOCTYPE html>\n  <html>\n    <head>\n    <body>\n      <p id=\"a\">\n        \"x\"\n        <b>\n          \"y\"\n"
    );
}
#[test]
fn void_and_p_autoclose() {
    assert_eq!(
        snap("<p>a<p>b<br>c"),
        "#document\n  <html>\n    <head>\n    <body>\n      <p>\n        \"a\"\n      <p>\n        \"b\"\n        <br>\n        \"c\"\n"
    );
}
#[test]
fn stray_end_tag_ignored() {
    assert_eq!(
        snap("</div>a"),
        "#document\n  <html>\n    <head>\n    <body>\n      \"a\"\n"
    );
}
#[test]
fn adoption_agency_with_furthest_block() {
    // WHATWG 13.2.10.2 example: <b><p></b></p>
    assert_eq!(
        snap("<b>1<p>2</b>3</p>"),
        "#document
  <html>
    <head>
    <body>
      <b>
        \"1\"
      <p>
        <b>
          \"2\"
        \"3\"
"
    );
}
#[test]
fn tables_and_foster_parenting() {
    // WHATWG example: A<table>B<tr>C</tr>D</table> -> one text node "ABCD" before the table.
    assert_eq!(
        snap("A<table>B<tr>C</tr>D</table>"),
        "#document
  <html>
    <head>
    <body>
      \"ABCD\"
      <table>
        <tbody>
          <tr>
"
    );
}
#[test]
fn stale_ids_rejected() {
    let mut d = Document::new();
    let a = d.create_element("a");
    d.remove(a);
    assert!(d.node(a).is_none());
    let b = d.create_element("b");
    assert_eq!(a.index, b.index);
    assert!(d.node(a).is_none());
    assert!(d.node(b).is_some());
}
#[test]
fn depth_limit() {
    let s = "<div>".repeat(600);
    assert_eq!(
        parse(&s, aeris_html::Limits::default()).err(),
        Some(ParseError::LimitExceeded("tree depth"))
    );
}
#[test]
fn simple_formatting_end_and_reconstruct() {
    assert_eq!(
        snap("<b><i>x</b>y</i>"),
        "#document\n  <html>\n    <head>\n    <body>\n      <b>\n        <i>\n          \"x\"\n      <i>\n        \"y\"\n"
    );
    assert_eq!(
        snap("<p><b>x</p>y"),
        "#document\n  <html>\n    <head>\n    <body>\n      <p>\n        <b>\n          \"x\"\n      <b>\n        \"y\"\n"
    );
}
#[test]
fn list_items_and_head_elements() {
    assert_eq!(
        snap("<meta charset=utf-8><ul><li>a<li>b</ul>"),
        "#document\n  <html>\n    <head>\n      <meta charset=\"utf-8\">\n    <body>\n      <ul>\n        <li>\n          \"a\"\n        <li>\n          \"b\"\n"
    );
}
#[test]
fn text_mode_elements() {
    assert_eq!(
        snap("<title>a&amp;b</title>x"),
        "#document\n  <html>\n    <head>\n      <title>\n        \"a&b\"\n    <body>\n      \"x\"\n"
    );
    assert_eq!(
        snap("<script>1<2</script><textarea>\nx</textarea>"),
        "#document\n  <html>\n    <head>\n      <script>\n        \"1<2\"\n    <body>\n      <textarea>\n        \"x\"\n"
    );
    assert_eq!(
        snap("<head></head><style>a</style>b"),
        "#document\n  <html>\n    <head>\n      <style>\n        \"a\"\n    <body>\n      \"b\"\n"
    );
    assert_eq!(
        snap("<p><noscript>x</noscript>"),
        "#document\n  <html>\n    <head>\n    <body>\n      <p>\n        <noscript>\n          \"x\"\n"
    );
}
#[test]
fn noscript_in_head_depends_on_scripting() {
    let off = parse(
        "<noscript><link></noscript><p>x",
        aeris_html::Limits::default(),
    )
    .unwrap()
    .snapshot();
    assert!(
        off.contains(
            "    <head>
      <noscript>
        <link>"
        ),
        "{off}"
    );
    let on = crate::parse_with(
        "<noscript><p>raw</noscript>",
        crate::ParseOptions {
            limits: aeris_html::Limits::default(),
            scripting: true,
        },
    )
    .unwrap()
    .snapshot();
    assert!(
        on.contains(
            "<noscript>
        \"<p>raw\""
        ),
        "{on}"
    );
}

#[test]
fn mutation_primitives_and_errors() {
    let mut d = parse("<div id=a><p>x</p></div>", aeris_html::Limits::default()).unwrap();
    let body = d.find_first("body").unwrap();
    let div = d.find_first("div").unwrap();
    let p = d.find_first("p").unwrap();
    let e0 = d.epoch;
    let s = d.create_element("span");
    d.insert_before(div, s, Some(p)).unwrap();
    assert!(d.epoch > e0);
    assert_eq!(d.node(div).unwrap().children, vec![s, p]);
    assert_eq!(
        d.insert_before(p, div, None),
        Err(DomError::HierarchyRequest)
    );
    assert_eq!(d.insert_before(div, s, Some(body)), Err(DomError::NotFound));
    assert_eq!(d.remove_child(body, p), Err(DomError::NotFound));
    d.remove_child(div, p).unwrap();
    assert_eq!(d.node(p).unwrap().parent, None);
    d.set_attr(s, "class", "c1");
    assert_eq!(d.attr(s, "class"), Some("c1"));
    d.set_attr(s, "class", "c2");
    d.remove_attr(s, "id");
    assert_eq!(d.attr(s, "class"), Some("c2"));
    d.set_text_content(s, "a<b&c");
    assert_eq!(d.text_content(div), "a<b&c");
    assert_eq!(d.inner_html(div), "<span class=\"c2\">a&lt;b&amp;c</span>");
}

#[test]
fn serialization_rules() {
    let d = parse(
        "<style>a>b</style><p title='a\"b&amp;'>x<br>y<!--c--></p>",
        aeris_html::Limits::default(),
    )
    .unwrap();
    let body = d.find_first("body").unwrap();
    assert_eq!(
        d.inner_html(body),
        "<p title=\"a&quot;b&amp;\">x<br>y<!--c--></p>"
    );
    let head = d.find_first("head").unwrap();
    assert_eq!(d.inner_html(head), "<style>a>b</style>");
}

#[test]
fn quirks_mode_from_doctype_and_processing_instructions() {
    let m = |s: &str| parse(s, aeris_html::Limits::default()).unwrap().mode;
    assert_eq!(m("<!DOCTYPE html>"), QuirksMode::NoQuirks);
    assert_eq!(m("<p>no doctype"), QuirksMode::Quirks);
    assert_eq!(
        m("<!DOCTYPE html PUBLIC \"-//W3C//DTD HTML 4.01 Transitional//EN\">"),
        QuirksMode::Quirks
    );
    assert_eq!(m("<!DOCTYPE html PUBLIC \"-//W3C//DTD HTML 4.01 Transitional//EN\" \"http://www.w3.org/TR/html4/loose.dtd\">"), QuirksMode::LimitedQuirks);
    assert_eq!(
        m("<!DOCTYPE html PUBLIC \"-//W3C//DTD XHTML 1.0 Strict//EN\" \"x\">"),
        QuirksMode::NoQuirks
    );
    let d = parse(
        "<!DOCTYPE html><?target some data?><p>x",
        aeris_html::Limits::default(),
    )
    .unwrap();
    assert!(
        d.snapshot().contains("<?target some data?>")
            || d.snapshot().contains("<?target some data>"),
        "{}",
        d.snapshot()
    );
}

#[test]
fn xml_parser_namespaces_entities_cdata() {
    let src = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html PUBLIC \"-//W3C//DTD XHTML 1.1//EN\" \"http://www.w3.org/TR/xhtml11/DTD/xhtml11.dtd\">\n<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><style type=\"text/css\"><![CDATA[ p > b { color: red } ]]></style></head>\n<body><p class=\"a\n b\">x&amp;&#x41;&nbsp;<br/><svg:svg xmlns:svg=\"http://www.w3.org/2000/svg\"><svg:rect/></svg:svg><foo xmlns=\"urn:x\"/></p></body></html>";
    let d = parse_xml(src, aeris_html::Limits::default()).unwrap();
    let style = d.find_first("style").unwrap();
    assert_eq!(d.text_content(style), " p > b { color: red } ");
    let p = d.find_first("p").unwrap();
    assert_eq!(d.attr(p, "class"), Some("a  b"));
    assert!(d.text_content(p).starts_with("x&A\u{a0}"));
    assert_eq!(d.ns(d.find_first("rect").unwrap()), Some(Ns::Svg));
    assert_eq!(d.ns(d.find_first("foo").unwrap()), Some(Ns::Other));
    assert_eq!(d.ns(p), Some(Ns::Html));
    let bad = |s: &str| parse_xml(s, aeris_html::Limits::default()).is_err();
    assert!(bad("<a><b></a></b>"));
    assert!(bad("<a x='1' x='2'/>"));
    assert!(
        bad("<a>&nbsp;</a>"),
        "HTML entities need an XHTML public id"
    );
    assert!(bad("<p:a/>"), "unbound prefix");
    assert!(bad("<a/><b/>"));
    assert!(bad("<a>x"));
}
