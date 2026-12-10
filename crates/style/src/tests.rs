use super::*;
use aeris_dom::{parse, Document, NodeData, NodeId};

fn doc(s: &str) -> Document {
    parse(s, aeris_html::Limits::default()).unwrap()
}
fn find(d: &Document, name: &str, nth: usize) -> NodeId {
    let mut out = vec![];
    let mut st = vec![d.root];
    while let Some(id) = st.pop() {
        let n = d.node(id).unwrap();
        if let NodeData::Element { name: en, .. } = &n.data {
            if en == name {
                out.push(id);
            }
        }
        st.extend(n.children.iter().rev());
    }
    out[nth]
}
fn ctx() -> Context {
    Context {
        viewport_w: 800.0,
        viewport_h: 600.0,
        scripting: false,
    }
}

#[test]
fn ua_defaults_and_inheritance() {
    let d = doc("<body><h1>x<span>y</span></h1><p>z</p><head-ish></head-ish>");
    let s = compute(&d, ctx());
    let h1 = s.get(find(&d, "h1", 0)).unwrap();
    assert_eq!(h1.display, Display::Block);
    assert_eq!(h1.font_size, 32.0);
    assert_eq!(h1.font_weight, 700);
    let span = s.get(find(&d, "span", 0)).unwrap();
    assert_eq!(span.display, Display::Inline);
    assert_eq!(span.font_size, 32.0);
    assert_eq!(span.font_weight, 700);
    let body = s.get(find(&d, "body", 0)).unwrap();
    assert_eq!(body.margin, [Lpa::Px(8.0); 4]);
    assert_eq!(s.get(find(&d, "head", 0)).unwrap().display, Display::None);
}

#[test]
fn cascade_order_specificity_important_and_style_attr() {
    let d = doc(
        "<style>p{color:red} .a{color:green} p{color:blue!important} #i{color:yellow}</style>\
         <p class=a id=i>1</p><p class=a style='color: #010203 !important'>2</p><p style='color:rgb(9 8 7)' class=a>3</p>",
    );
    let s = compute(&d, ctx());
    assert_eq!(s.get(find(&d, "p", 0)).unwrap().color, Rgba(0, 0, 255, 255));
    assert_eq!(s.get(find(&d, "p", 1)).unwrap().color, Rgba(1, 2, 3, 255));
    assert_eq!(s.get(find(&d, "p", 2)).unwrap().color, Rgba(0, 0, 255, 255));
}

#[test]
fn selectors_match() {
    let d = doc("<style>div > p + p {color: red} ul li:first-child {color: lime} [title=t] {color: #abc}</style><div><p>a</p><p>b</p></div><ul><li>x<li>y</ul><b title=t>q</b>");
    let s = compute(&d, ctx());
    assert_eq!(s.get(find(&d, "p", 0)).unwrap().color, Rgba(0, 0, 0, 255));
    assert_eq!(s.get(find(&d, "p", 1)).unwrap().color, Rgba(255, 0, 0, 255));
    assert_eq!(
        s.get(find(&d, "li", 0)).unwrap().color,
        Rgba(0, 255, 0, 255)
    );
    assert_eq!(s.get(find(&d, "li", 1)).unwrap().color, Rgba(0, 0, 0, 255));
    assert_eq!(
        s.get(find(&d, "b", 0)).unwrap().color,
        Rgba(0xaa, 0xbb, 0xcc, 255)
    );
}

#[test]
fn units_and_shorthands() {
    let d = doc("<style>html{font-size:20px} div{font-size:1.5em; margin: 1rem auto; padding: 1em 2px 3% ; border: 2px solid red; width: 50vw} span{font-size: 50%}</style><div><span>x</span></div>");
    let s = compute(&d, ctx());
    let div = s.get(find(&d, "div", 0)).unwrap();
    assert_eq!(div.font_size, 30.0);
    assert_eq!(
        div.margin,
        [Lpa::Px(20.0), Lpa::Auto, Lpa::Px(20.0), Lpa::Auto]
    );
    assert_eq!(
        div.padding,
        [Lpa::Px(30.0), Lpa::Px(2.0), Lpa::Percent(3.0), Lpa::Px(2.0)]
    );
    assert_eq!(div.border_width, [2.0; 4]);
    assert_eq!(div.border_style, [BorderStyle::Solid; 4]);
    assert_eq!(div.border_color, [Rgba(255, 0, 0, 255); 4]);
    assert_eq!(div.width, Lpa::Px(400.0));
    assert_eq!(s.get(find(&d, "span", 0)).unwrap().font_size, 15.0);
}

#[test]
fn border_width_zero_when_style_none() {
    let d = doc("<style>div{border-width: 5px}</style><div></div>");
    let s = compute(&d, ctx());
    assert_eq!(s.get(find(&d, "div", 0)).unwrap().border_width, [0.0; 4]);
}

#[test]
fn keywords_inherit_initial_and_currentcolor() {
    let d = doc("<style>div{color: red; border: 1px solid} p{color: initial; background-color: inherit} body{background-color: #00ff0080}</style><div><p>x</p></div>");
    let s = compute(&d, ctx());
    let div = s.get(find(&d, "div", 0)).unwrap();
    assert_eq!(div.border_color[0], Rgba(255, 0, 0, 255));
    let p = s.get(find(&d, "p", 0)).unwrap();
    assert_eq!(p.color, Rgba(0, 0, 0, 255));
    assert_eq!(p.background_color, Rgba(0, 0, 0, 0)); // inherits div's transparent
}

#[test]
fn unsupported_is_reported() {
    let d = doc("<style>@font-face{} @media print{p{color:blue}} p{float:left; color: red; mask: none} p::selection{}</style><link rel=stylesheet href=x.css><p>x</p>");
    let s = compute(&d, ctx());
    assert!(s.unsupported.iter().any(|u| u == "@font-face"));
    assert!(s.unsupported.iter().any(|u| u == "property mask"));
    assert!(s.unsupported.iter().any(|u| u == "::selection"));
    let p = s.get(find(&d, "p", 0)).unwrap();
    assert_eq!(p.float, Float::Left);
    assert_eq!(p.display, Display::Block, "floats are blockified");
    assert_eq!(
        p.color,
        Rgba(255, 0, 0, 255),
        "@media print rules do not apply"
    );
    assert!(s
        .unsupported
        .iter()
        .any(|u| u == "<link rel=stylesheet> loading"));
}

#[test]
fn pseudo_elements_shorthands_and_new_properties() {
    let d = doc("<style>p::before{content: 'a' counter(c) attr(title); color: lime} p{font: italic bold 20px/2 Ahem, monospace; position: absolute; top: 5%; z-index: 3; list-style: square inside}</style><p title=t>x</p>");
    let s = compute(&d, ctx());
    let p = find(&d, "p", 0);
    let ps = s.get(p).unwrap();
    assert!(ps.italic);
    assert_eq!(ps.font_weight, 700);
    assert_eq!(ps.font_size, 20.0);
    assert_eq!(ps.line_height, LineHeight::Number(2.0));
    assert_eq!(
        ps.font_family,
        vec!["Ahem".to_string(), "monospace".to_string()]
    );
    assert_eq!(ps.position, Position::Absolute);
    assert_eq!(ps.inset[0], Lpa::Percent(5.0));
    assert_eq!(ps.z_index, Some(3));
    assert_eq!(ps.list_style_type, "square");
    assert!(ps.list_style_inside);
    let b = s.pseudo(p, PseudoElement::Before).unwrap();
    assert_eq!(b.color, Rgba(0, 255, 0, 255));
    assert_eq!(b.font_size, 20.0);
    assert_eq!(b.content.as_ref().unwrap().len(), 3);
    assert!(s.pseudo(p, PseudoElement::After).is_none());
}

#[test]
fn calc_lengths() {
    let d = doc("<style>div{font-size:10px; margin-left: calc(40px / 4); width: calc(50% - 2 * (1em + 5px)); height: calc(1em * 3); padding-left: calc(5px - 10px); margin-right: calc(10px + 1); margin-top: calc(0); margin-bottom: 7px; margin-bottom: calc(2px +3px)}</style><div></div>");
    let s = compute(&d, ctx());
    let div = s.get(find(&d, "div", 0)).unwrap();
    assert_eq!(div.margin[3], Lpa::Px(10.0));
    assert_eq!(div.width, Lpa::Calc(-30.0, 50.0));
    assert_eq!(div.width.resolve(Some(200.0)), Some(70.0));
    assert_eq!(div.height, Lpa::Px(30.0));
    // Negative padding clamps to 0.
    assert_eq!(div.padding[3], Lpa::Px(0.0));
    // Invalid: number + length, a bare number, and `+3px` without whitespace.
    assert_eq!(div.margin[1], Lpa::Px(0.0));
    assert_eq!(div.margin[0], Lpa::Px(0.0));
    assert_eq!(div.margin[2], Lpa::Px(7.0));
}

#[test]
fn logical_properties_map_to_physical_sides() {
    let d = doc("<style>div{margin-inline-start:5px; margin-left:7px; padding-block:1px 2px; inline-size:30px; border-inline-end: 4px solid red} p{direction:rtl; margin-inline: 1px 2px; inset-inline-start: 3px} </style><div></div><p></p>");
    let s = compute(&d, ctx());
    let div = s.get(find(&d, "div", 0)).unwrap();
    // margin-left declared later wins over margin-inline-start.
    assert_eq!(div.margin[3], Lpa::Px(7.0));
    assert_eq!(div.padding[0], Lpa::Px(1.0));
    assert_eq!(div.padding[2], Lpa::Px(2.0));
    assert_eq!(div.width, Lpa::Px(30.0));
    assert_eq!(div.border_width[1], 4.0);
    assert_eq!(div.border_style[1], BorderStyle::Solid);
    let p = s.get(find(&d, "p", 0)).unwrap();
    assert_eq!(p.margin[1], Lpa::Px(1.0));
    assert_eq!(p.margin[3], Lpa::Px(2.0));
    assert_eq!(p.inset[1], Lpa::Px(3.0));
}

#[test]
fn ex_and_ch_use_font_metrics() {
    struct M;
    impl StyleLoader for M {
        fn load(&self, _: Option<&str>, _: &str) -> Option<(String, String)> {
            None
        }
        fn font_ratios(&self, f: &[String], _: u16, _: bool) -> Option<(f32, f32)> {
            (f.first().map(|s| s.as_str()) == Some("Ahem")).then_some((0.8, 1.0))
        }
    }
    let d = doc("<style>body{font:10px serif} div{font:20px Ahem; width:2ex; height:3ch; font-size:2ex}</style><body><div></div>");
    let s = compute_with(&d, ctx(), &M);
    let div = s.get(find(&d, "div", 0)).unwrap();
    // font-size ex uses the parent's font (serif: 0.5 fallback): 2 * 0.5 * 10 = 10.
    assert_eq!(div.font_size, 10.0);
    assert_eq!(div.width, Lpa::Px(16.0));
    assert_eq!(div.height, Lpa::Px(30.0));
    // Without metrics: 0.5em.
    let s = compute(&d, ctx());
    assert_eq!(s.get(find(&d, "div", 0)).unwrap().width, Lpa::Px(10.0));
}

#[test]
fn computed_values_serialize() {
    let d = doc("<style>div{display:inline-block; color:rgba(255,0,0,0.5); margin:1px 2.5px; width:calc(50% + 4px); font-family: Times New Roman, serif; border-top:2px dashed blue; white-space:pre-wrap; z-index:3; position:relative}</style><div></div>");
    let s = compute(&d, ctx());
    let div = s.get(find(&d, "div", 0)).unwrap();
    let v = |p: &str| div.serialize(p).unwrap_or_else(|| format!("?{p}"));
    assert_eq!(v("display"), "inline-block");
    assert_eq!(v("color"), "rgba(255, 0, 0, 0.5)");
    assert_eq!(v("margin-right"), "2.5px");
    assert_eq!(v("width"), "calc(50% + 4px)");
    assert_eq!(v("font-family"), "\"Times New Roman\", serif");
    assert_eq!(v("border-top-style"), "dashed");
    assert_eq!(v("border-top-color"), "rgb(0, 0, 255)");
    assert_eq!(v("border-left-width"), "0px");
    assert_eq!(v("white-space"), "pre-wrap");
    assert_eq!(v("z-index"), "3");
    assert_eq!(v("max-width"), "none");
    assert!(div.serialize("grid-template-columns").is_none());
    for p in serialize::SERIALIZED_PROPERTIES {
        assert!(div.serialize(p).is_some(), "{p}");
    }
}

#[test]
fn custom_properties_and_var() {
    let d = doc(
        "<style>:root{--c: #00ff00; --m: 3px 5px; --a: var(--b); --b: var(--a)}\
         div{color: var(--c); margin: var(--m); padding-left: var(--nope, 7px)}\
         p{--c: blue; color: var(--c)} i{color: var(--a, red)} b{color: var(--nope)}\
         em{--x: var(--c) ; border-left: 2px solid var(--x)}</style>\
         <div><p>a</p><i>b</i><b>c</b><em>d</em></div>",
    );
    let s = compute(&d, ctx());
    let div = s.get(find(&d, "div", 0)).unwrap();
    assert_eq!(div.color, Rgba(0, 255, 0, 255));
    assert_eq!(
        div.margin,
        [Lpa::Px(3.0), Lpa::Px(5.0), Lpa::Px(3.0), Lpa::Px(5.0)]
    );
    assert_eq!(div.padding[3], Lpa::Px(7.0));
    assert_eq!(s.get(find(&d, "p", 0)).unwrap().color, Rgba(0, 0, 255, 255));
    // Cyclic --a/--b are invalid: the fallback applies.
    assert_eq!(s.get(find(&d, "i", 0)).unwrap().color, Rgba(255, 0, 0, 255));
    // Missing without fallback: invalid at computed-value time = unset (inherits green).
    assert_eq!(s.get(find(&d, "b", 0)).unwrap().color, Rgba(0, 255, 0, 255));
    let em = s.get(find(&d, "em", 0)).unwrap();
    assert_eq!(em.border_width[3], 2.0);
    assert_eq!(em.border_color[3], Rgba(0, 255, 0, 255));
}

#[test]
fn p03_forgiving_selectors_keep_valid_branches() {
    let d = doc(
        "<style>p {color:black} :is(p, :unknown, ::before) {color:red} \
        b:where(.x, :not(:unknown), ::after) {color:blue} \
        :not(.missing, :unknown), i {color:lime} \
        :is(:unknown, ::after) {color:lime}</style><p></p><b class=x></b><i></i>",
    );
    let s = compute(&d, ctx());
    for (name, color) in [
        ("p", Rgba(255, 0, 0, 255)),
        ("b", Rgba(0, 0, 255, 255)),
        ("i", Rgba(0, 0, 0, 255)),
    ] {
        assert_eq!(s.get(find(&d, name, 0)).unwrap().color, color, "{name}");
    }
}

#[test]
fn p03_fieldset_legend_and_option_states() {
    let d = doc("<fieldset disabled><span></span><legend><input></legend>\
        <legend><input></legend><fieldset><legend><button></button></legend></fieldset>\
        <select><optgroup disabled><option></option></optgroup><option></option></select></fieldset>");
    let disabled = aeris_css::parse_selector_list(":disabled")
        .unwrap()
        .remove(0);
    let enabled = aeris_css::parse_selector_list(":enabled")
        .unwrap()
        .remove(0);
    for (tag, index, state) in [
        ("fieldset", 0, Some(true)),
        ("fieldset", 1, Some(true)),
        ("span", 0, None),
        ("input", 0, Some(false)),
        ("input", 1, Some(true)),
        ("button", 0, Some(true)),
        ("select", 0, Some(true)),
        ("optgroup", 0, Some(true)),
        ("option", 0, Some(true)),
        ("option", 1, Some(false)),
    ] {
        let el = find(&d, tag, index);
        assert_eq!(
            (matches(&d, &disabled, el), matches(&d, &enabled, el)),
            (state == Some(true), state == Some(false)),
            "{tag} {index}"
        );
    }
}
