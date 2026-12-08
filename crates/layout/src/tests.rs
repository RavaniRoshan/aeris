use super::*;
use aeris_dom::parse;

fn lay(html: &str) -> Layout {
    let d = parse(html, aeris_html::Limits::default()).unwrap();
    let ctx = aeris_style::Context {
        viewport_w: 800.0,
        viewport_h: 600.0,
        scripting: false,
    };
    let s = aeris_style::compute(&d, ctx);
    layout(&d, &s, &AhemShaper, ctx)
}

fn lines(l: &Layout) -> Vec<String> {
    l.dump().lines().map(|s| s.trim().to_string()).collect()
}

#[test]
fn body_margin_collapses_with_paragraph() {
    let l = lay("<p>hello world</p>");
    let d = lines(&l);
    assert_eq!(d[0], "block <html> 0,0 800x51.2");
    assert_eq!(d[1], "block <body> 8,16 784x19.2");
    assert_eq!(d[2], "block <p> 8,16 784x19.2");
    assert_eq!(d[3], "line 8,16 784x19.2");
    assert_eq!(d[4], "text \"hello\" 8,30.4 80");
    assert_eq!(d[5], "text \" \" 88,30.4 16");
    assert_eq!(d[6], "text \"world\" 104,30.4 80");
}

#[test]
fn wraps_at_spaces_and_drops_trailing_space() {
    let l = lay("<body style='margin:0'><div style='width:100px'>aa bb cc</div>");
    let d = lines(&l);
    let ls: Vec<&String> = d.iter().filter(|x| x.starts_with("line")).collect();
    assert_eq!(ls.len(), 2);
    assert!(d.contains(&"text \"cc\" 0,33.6 32".to_string()), "{d:#?}");
}

#[test]
fn auto_margins_center_fixed_width() {
    let l = lay("<body style='margin:0'><div style='width:100px;margin:0 auto;height:10px'></div>");
    assert!(
        lines(&l).contains(&"block <div> 350,0 100x10".to_string()),
        "{:#?}",
        lines(&l)
    );
}

#[test]
fn sibling_margins_collapse_and_border_blocks_parent_collapse() {
    let l = lay("<body style='margin:0'><div style='margin:20px;height:10px'></div><div style='margin:30px;height:10px'></div>");
    let d = lines(&l);
    assert!(
        d.contains(&"block <div> 20,20 760x10".to_string()),
        "{d:#?}"
    );
    assert!(
        d.contains(&"block <div> 30,60 740x10".to_string()),
        "{d:#?}"
    );
    let l = lay("<body style='margin:0;border-top:1px solid'><div style='margin-top:20px;height:10px'></div>");
    assert!(
        lines(&l).contains(&"block <div> 0,21 800x10".to_string()),
        "{:#?}",
        lines(&l)
    );
}

#[test]
fn padding_border_and_percentages() {
    let l =
        lay("<body style='margin:0'><div style='width:50%;padding:10px;border:5px solid'>x</div>");
    let d = lines(&l);
    assert!(
        d.contains(&"block <div> 0,0 430x49.2".to_string()),
        "{d:#?}"
    );
    assert!(d.contains(&"line 15,15 400x19.2".to_string()), "{d:#?}");
}

#[test]
fn text_align_and_inline_formatting() {
    let l = lay("<body style='margin:0'><p style='text-align:center;margin:0'>ab <b>cd</b></p>");
    let d = lines(&l);
    // "ab cd" = 5 * 16 = 80 wide, centered in 800.
    assert!(d.contains(&"text \"ab\" 360,14.4 32".to_string()), "{d:#?}");
    assert!(d.contains(&"text \"cd\" 408,14.4 32".to_string()), "{d:#?}");
}

#[test]
fn whitespace_collapsing_and_pre() {
    let l = lay("<body style='margin:0'><div>  a \n\n  b  </div><pre style='margin:0'>x\ny</pre>");
    let d = lines(&l);
    assert!(d.contains(&"text \"a\" 0,14.4 16".to_string()), "{d:#?}");
    assert!(d.contains(&"text \"b\" 32,14.4 16".to_string()), "{d:#?}");
    assert_eq!(
        d.iter().filter(|x| x.starts_with("line")).count(),
        3,
        "{d:#?}"
    );
}

#[test]
fn br_and_display_none() {
    let l = lay("<body style='margin:0'><div>a<br>b<span style='display:none'>zz</span></div>");
    let d = lines(&l);
    assert_eq!(d.iter().filter(|x| x.starts_with("line")).count(), 2);
    assert!(!d.iter().any(|x| x.contains("zz")));
}

#[test]
fn whitespace_between_blocks_creates_no_lines() {
    let l = lay(
        "<body style='margin:0'>\n<div style='height:5px'></div>\n<div style='height:5px'></div>\n",
    );
    let d = lines(&l);
    assert_eq!(
        d.iter().filter(|x| x.starts_with("line")).count(),
        0,
        "{d:#?}"
    );
    assert!(d.contains(&"block <div> 0,5 800x5".to_string()), "{d:#?}");
}

#[test]
fn unsupported_reported() {
    let l = lay("<img src=a.png><div style='display:inline-block'>x</div><ul><li>a</ul>");
    assert!(
        l.unsupported.iter().any(|u| u == "replaced element <img>"),
        "{:?}",
        l.unsupported
    );
    assert!(
        l.unsupported
            .iter()
            .any(|u| u.starts_with("display: inline-block")),
        "{:?}",
        l.unsupported
    );
    assert!(
        l.unsupported.iter().any(|u| u == "list markers"),
        "{:?}",
        l.unsupported
    );
}

#[test]
fn display_list_orders_background_before_text() {
    let l = lay("<body style='margin:0;background:#fff'><p style='background:red;margin:0'>a</p>");
    let dl = display_list(&l);
    assert_eq!(dl.background, Rgba(255, 255, 255, 255));
    let first_rect = dl
        .items
        .iter()
        .position(|i| matches!(i, Item::Rect { color, .. } if *color == Rgba(255, 0, 0, 255)));
    let first_text = dl
        .items
        .iter()
        .position(|i| matches!(i, Item::Glyphs { .. }));
    assert!(first_rect.unwrap() < first_text.unwrap());
}
