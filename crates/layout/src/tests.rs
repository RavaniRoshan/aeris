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
    assert_eq!(d[0], "block <html> 0,0 800x48", "{d:?}");
    assert_eq!(d[1], "block <body> 8,16 784x16", "{d:?}");
    assert_eq!(d[2], "block <p> 8,16 784x16", "{d:?}");
    assert_eq!(d[3], "line 8,16 784x16", "{d:?}");
    assert_eq!(d[4], "text \"hello\" 8,28.8 80", "{d:?}");
}

fn find<'a>(d: &'a [String], prefix: &str) -> &'a str {
    d.iter()
        .find(|l| l.starts_with(prefix))
        .map(|s| s.as_str())
        .unwrap_or("")
}

#[test]
fn floats_shorten_lines_and_clear() {
    let l = lay("<body style='margin:0;font:10px Ahem'><div style='float:left;width:100px;height:50px'></div><p style='margin:0'>xx</p><div id=c style='clear:left;height:5px'></div>");
    let d = lines(&l);
    assert!(!find(&d, "block <div> 0,0 100x50").is_empty(), "{d:?}");
    assert!(
        !find(&d, "line 100,0").is_empty(),
        "line beside float: {d:?}"
    );
    assert!(
        d.iter().any(|x| x.starts_with("block <div> 0,50 800x5")),
        "clearance: {d:?}"
    );
}

#[test]
fn margins_collapse_through_empty_and_parent() {
    let l = lay("<body style='margin:0'><div style='margin-top:20px'><div style='margin-top:30px'></div><p style='margin:10px 0;height:10px'></p></div>");
    let d = lines(&l);
    // Empty child's 30px collapses with parent's 20px and p's 10px: max = 30.
    assert!(
        d.iter().any(|x| x.starts_with("block <p> 0,30 800x10")),
        "{d:?}"
    );
}

#[test]
fn absolute_and_relative_positioning() {
    let l = lay("<body style='margin:0'><div style='position:relative;left:10px;top:5px;height:100px'><span style='position:absolute;right:0;bottom:0;width:20px;height:30px'></span></div>");
    let d = lines(&l);
    assert!(
        d.iter().any(|x| x.starts_with("block <div> 10,5 800x100")),
        "{d:?}"
    );
    assert!(
        d.iter().any(|x| x.starts_with("block <span> 790,75 20x30")),
        "{d:?}"
    );
}

#[test]
fn inline_block_baseline_and_shrink_to_fit() {
    let l = lay("<body style='margin:0;font:10px/1 Ahem'><span style='display:inline-block;padding:5px'>abc</span>x</body>");
    let d = lines(&l);
    assert!(
        d.iter().any(|x| x.starts_with("block <span> 0,0 40x20")),
        "{d:?}"
    );
    // Following text shares the inline-block's baseline (5px padding + 8px ascent).
    assert!(d.iter().any(|x| x.starts_with("text \"x\" 40,13")), "{d:?}");
}

#[test]
fn generated_content_and_list_markers() {
    let l = lay("<style>p::before{content:'a' counter(n)} p{counter-increment:n}</style><p>b</p><ol><li>i</li></ol>");
    let d = lines(&l);
    assert!(d.iter().any(|x| x.starts_with("text \"a1\"")), "{d:?}");
    assert!(d.iter().any(|x| x.starts_with("text \"1. \"")), "{d:?}");
}

#[test]
fn table_columns_rows_and_spans() {
    let l = lay("<body style='margin:0'><table style='border-spacing:2px'><tr><td style='width:50px;height:20px'></td><td rowspan=2 style='width:30px'></td></tr><tr><td style='height:10px'></td></tr></table>");
    let d = lines(&l);
    // Columns 50+2 (td padding 1px each side) and 30+2 wide, spacing 2px: table 2+52+2+32+2 = 90.
    assert!(
        d.iter().any(|x| x.starts_with("block <table> 0,0 90x")),
        "{d:?}"
    );
    // Second-row cell sits below the first row: 2 + 22 + 2 = 26.
    assert!(
        d.iter().any(|x| x.starts_with("block <td> 2,26 52x12")),
        "{d:?}"
    );
}

#[test]
fn flex_grow_shrink_and_justify() {
    let l = lay("<body style='margin:0'><div style='display:flex;width:300px;height:50px'><p style='margin:0;flex:1 1 0;height:10px'></p><p style='margin:0;flex:2 1 0'></p></div>");
    let d = lines(&l);
    assert!(
        d.iter().any(|x| x.starts_with("block <p> 0,0 100x10")),
        "{d:?}"
    );
    // Second item has no height: stretched to the 50px line.
    assert!(
        d.iter().any(|x| x.starts_with("block <p> 100,0 200x50")),
        "{d:?}"
    );
    let l = lay("<body style='margin:0'><div style='display:flex;width:300px;justify-content:space-between;align-items:center;height:40px'><i style='display:block;width:50px;height:10px'></i><i style='display:block;width:50px;height:20px'></i></div>");
    let d = lines(&l);
    assert!(
        d.iter().any(|x| x.starts_with("block <i> 0,15 50x10")),
        "{d:?}"
    );
    assert!(
        d.iter().any(|x| x.starts_with("block <i> 250,10 50x20")),
        "{d:?}"
    );
}

#[test]
fn flex_column_wrap_and_order() {
    let l = lay("<body style='margin:0'><div style='display:flex;flex-wrap:wrap;width:100px'><i style='display:block;width:60px;height:10px;order:2'></i><i style='display:block;width:60px;height:20px'></i></div>");
    let d = lines(&l);
    // order:2 item placed after: second item first line, first item wraps.
    assert!(
        d.iter().any(|x| x.starts_with("block <i> 0,0 60x20")),
        "{d:?}"
    );
    assert!(
        d.iter().any(|x| x.starts_with("block <i> 0,20 60x10")),
        "{d:?}"
    );
    let l = lay("<body style='margin:0'><div style='display:flex;flex-direction:column;height:100px;width:80px'><i style='display:block;flex-grow:1'></i><i style='display:block;height:30px'></i></div>");
    let d = lines(&l);
    assert!(
        d.iter().any(|x| x.starts_with("block <i> 0,0 80x70")),
        "{d:?}"
    );
    assert!(
        d.iter().any(|x| x.starts_with("block <i> 0,70 80x30")),
        "{d:?}"
    );
}

#[test]
fn flex_row_reverse_places_first_item_at_main_end() {
    let l = lay("<body style='margin:0'><div style='display:flex;flex-direction:row-reverse;width:100px'><i style='display:block;width:30px;height:10px'></i><b style='display:block;width:20px;height:10px;margin-right:5px'></b></div>");
    let d = lines(&l);
    assert!(
        d.iter().any(|x| x.starts_with("block <i> 70,0 30x10")),
        "{d:?}"
    );
    assert!(
        d.iter().any(|x| x.starts_with("block <b> 45,0 20x10")),
        "{d:?}"
    );
}

#[test]
fn relative_atomic_inlines_are_offset() {
    let l = lay("<body style='margin:0;font:10px/1 Ahem'><span style='display:inline-block;width:20px;height:10px'></span><span style='display:inline-block;width:20px;height:10px;position:relative;left:2px;top:3px'></span><span style='display:inline-block;width:5px;height:5px;vertical-align:top;position:relative;top:4px'></span>");
    let d = lines(&l);
    assert!(
        d.iter().any(|x| x.starts_with("block <span> 22,3 20x10")),
        "{d:?}"
    );
    assert!(
        d.iter().any(|x| x.starts_with("block <span> 40,4 5x5")),
        "{d:?}"
    );
}

#[test]
fn float_in_nowrap_line_moves_below_unbreakable_content() {
    let l = lay("<body style='margin:0;font:10px/1 Ahem'><div style='width:100px;white-space:nowrap'>xxxx <span style='float:right;width:50px;height:5px'></span>yyyy</div>");
    let d = lines(&l);
    // "xxxx " (50px) + float (50px) fits, but "yyyy" cannot break away: float goes below.
    assert!(
        d.iter().any(|x| x.starts_with("block <span> 50,10 50x5")),
        "{d:?}"
    );
    let l = lay("<body style='margin:0;font:10px/1 Ahem'><div style='width:100px'>xxxx <span style='float:right;width:50px;height:5px'></span>yy</div>");
    let d = lines(&l);
    assert!(
        d.iter().any(|x| x.starts_with("block <span> 50,0 50x5")),
        "{d:?}"
    );
}

#[test]
fn first_letter_wraps_punctuation_and_letter() {
    let l = lay("<style>div::first-letter{font-size:20px} p::first-letter{float:left;width:30px;height:30px}</style><body style='margin:0;font:10px/1 Ahem'><div> \"(T)\"est</div><p style='margin:0'><span>-ab</span></p>");
    let d = lines(&l);
    assert!(
        d.iter().any(|x| x == "text \"\\\"(T)\\\"\" 0,16 100"),
        "{d:?}"
    );
    assert!(
        d.iter().any(|x| x.starts_with("text \"est\" 100,16")),
        "{d:?}"
    );
    // '-' is dash punctuation: it is the first letter itself; 'a' is not included.
    assert!(
        d.iter().any(|x| x == "block <anonymous> 0,20 30x30"),
        "{d:?}"
    );
    assert!(d.iter().any(|x| x == "text \"-\" 0,28 10"), "{d:?}");
    assert!(d.iter().any(|x| x == "text \"ab\" 30,28 20"), "{d:?}");
}

#[test]
fn hit_test_finds_topmost_element() {
    let d = parse("<body style='margin:0;font:10px/1 Ahem'><div id=a style='height:50px'><span id=s>xx</span></div><div id=p style='position:absolute;left:0;top:0;width:5px;height:5px'></div><div style='overflow:hidden;height:10px'><div id=big style='height:100px'></div></div>", aeris_html::Limits::default()).unwrap();
    let ctx = aeris_style::Context {
        viewport_w: 800.0,
        viewport_h: 600.0,
        scripting: false,
    };
    let s = aeris_style::compute(&d, ctx);
    let l = layout(&d, &s, &AhemShaper, ctx);
    let id = |n: Option<NodeId>| n.and_then(|n| d.attr(n, "id")).unwrap_or("-").to_string();
    assert_eq!(id(hit_test(&l, 15.0, 5.0)), "s"); // text inside span
    assert_eq!(id(hit_test(&l, 50.0, 5.0)), "a"); // block background
    assert_eq!(id(hit_test(&l, 2.0, 2.0)), "p"); // positioned box above in-flow content
    assert_eq!(id(hit_test(&l, 5.0, 55.0)), "big");
    // Clipped by overflow:hidden: falls through to the root/body.
    assert_ne!(id(hit_test(&l, 5.0, 80.0)), "big");
}

#[test]
fn p03_auto_width_centers_after_max_width_constraint() {
    let layout = lay("<body style='margin:0'><main style='max-width:50%;box-sizing:border-box;padding:10px;margin:auto;height:40px'></main></body>");
    let dump = lines(&layout);
    assert!(
        dump.iter().any(|l| l == "block <main> 200,0 400x40"),
        "{dump:?}"
    );
}

#[test]
fn p03_overconstrained_blocks_use_containing_block_direction() {
    // CSS 2 §10.3.3/§10.4: after min-width makes the box wider than its containing
    // block, the margin calculation repeats against the *containing block's*
    // direction: in an rtl containing block margin-left absorbs the overflow
    // (negative used value, box overflows to the left); in an ltr containing
    // block margin-right does, leaving margin-left at its specified value.
    for (parent, child, margin, expected) in [
        ("ltr", "rtl", "0 0 0 auto", -100),
        ("ltr", "rtl", "0 8px 0 4px", 4),
        ("rtl", "ltr", "0 0 0 auto", -100),
        ("rtl", "ltr", "0 8px 0 4px", -108),
    ] {
        let layout = lay(&format!("<body style='margin:0'><section style='width:200px;direction:{parent}'><div style='direction:{child};min-width:300px;margin:{margin};height:10px'></div></section></body>"));
        let dump = lines(&layout);
        let geometry = format!("block <div> {expected},0 300x10");
        assert!(dump.contains(&geometry), "{geometry}: {dump:?}");
    }
}
