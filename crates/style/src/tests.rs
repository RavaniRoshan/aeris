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
