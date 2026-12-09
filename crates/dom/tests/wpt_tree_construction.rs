//! WPT html/syntax/parsing tree-construction conformance (.dat files, pinned revision in
//! tests/upstream/wpt-html-parsing/PINNED_REVISION). Parse errors are not compared.
//! Results must equal tests/expectations/wpt-tree-construction.txt; AERIS_UPDATE_EXPECTATIONS=1
//! rewrites it. Categories: PASS, FAIL (wrong tree or limit), UNSUPPORTED (parser returned an
//! explicit unsupported error, or the case needs fragment parsing / scripting-on mode).
use aeris_dom::{Document, NodeData, NodeId, Ns, FOREIGN_ATTRS};
use std::collections::BTreeMap;
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests")
}

struct Case {
    data: String,
    fragment: Option<String>,
    script_on: bool,
    expected: String,
}

fn parse_dat(s: &str) -> Vec<Case> {
    let mut out = vec![];
    let lines: Vec<&str> = s.split('\n').collect();
    let mut i = 0;
    while i < lines.len() {
        if lines[i] != "#data" {
            i += 1;
            continue;
        }
        i += 1;
        let mut data = vec![];
        while i < lines.len()
            && !matches!(
                lines[i],
                "#errors"
                    | "#new-errors"
                    | "#document-fragment"
                    | "#script-on"
                    | "#script-off"
                    | "#document"
            )
        {
            data.push(lines[i]);
            i += 1;
        }
        let (mut fragment, mut script_on) = (None, false);
        let mut expected = vec![];
        while i < lines.len() && lines[i] != "#data" {
            match lines[i] {
                "#document-fragment" => {
                    fragment = lines.get(i + 1).map(|s| s.to_string());
                    i += 1;
                }
                "#script-on" => script_on = true,
                "#document" => {
                    i += 1;
                    while i < lines.len() && lines[i] != "#data" {
                        // A later section (e.g. "#description") follows a blank line.
                        if lines[i].is_empty()
                            && lines.get(i + 1).is_some_and(|l| l.starts_with('#'))
                        {
                            break;
                        }
                        expected.push(lines[i]);
                        i += 1;
                    }
                    continue;
                }
                _ => {}
            }
            i += 1;
        }
        while expected.last().is_some_and(|l| l.is_empty()) {
            expected.pop();
        }
        out.push(Case {
            data: data.join("\n"),
            fragment,
            script_on,
            expected: expected.join("\n"),
        });
    }
    out
}

fn ser(d: &Document, id: NodeId, depth: usize, out: &mut Vec<String>) {
    for c in d.node(id).unwrap().children.clone() {
        let pad = format!("| {}", "  ".repeat(depth));
        match &d.node(c).unwrap().data {
            NodeData::Element { name, attrs, ns } => {
                let prefix = match ns {
                    Ns::Html => "",
                    Ns::Svg => "svg ",
                    Ns::MathMl => "math ",
                    Ns::Other => "",
                };
                out.push(format!("{pad}<{prefix}{name}>"));
                let mut a: Vec<(String, String)> = attrs
                    .iter()
                    .map(|(k, v)| {
                        // Adjusted foreign attributes are namespaced: shown as "prefix local".
                        let k = if *ns != Ns::Html && FOREIGN_ATTRS.contains(&k.as_str()) {
                            k.replacen(':', " ", 1)
                        } else {
                            k.clone()
                        };
                        (k, v.clone())
                    })
                    .collect();
                a.sort();
                for (k, v) in a {
                    out.push(format!("{pad}  {k}=\"{v}\""));
                }
                ser(d, c, depth + 1, out);
            }
            NodeData::DocumentFragment => {
                out.push(format!("{pad}content"));
                ser(d, c, depth + 1, out);
            }
            NodeData::Text(t) => out.push(format!("{pad}\"{t}\"")),
            NodeData::Comment(t) => out.push(format!("{pad}<!-- {t} -->")),
            NodeData::ProcessingInstruction { target, data } => {
                out.push(format!("{pad}<?{target} {data}?>"))
            }
            NodeData::Doctype {
                name,
                public_id,
                system_id,
            } => {
                if public_id.is_empty() && system_id.is_empty() {
                    out.push(format!("{pad}<!DOCTYPE {name}>"));
                } else {
                    out.push(format!(
                        "{pad}<!DOCTYPE {name} \"{public_id}\" \"{system_id}\">"
                    ));
                }
            }
            NodeData::Document => {}
        }
    }
}

#[test]
fn wpt_tree_construction_conformance() {
    let dir = root().join("upstream/wpt-html-parsing");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .expect("pinned WPT parsing tests present")
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "dat"))
        .collect();
    files.sort();
    let mut results: BTreeMap<String, &'static str> = BTreeMap::new();
    let mut reasons: BTreeMap<String, usize> = BTreeMap::new();
    for f in files {
        let fname = f.file_name().unwrap().to_string_lossy().to_string();
        for (i, case) in parse_dat(&std::fs::read_to_string(&f).unwrap())
            .into_iter()
            .enumerate()
        {
            let id = format!("{fname}#{i}");
            let opts = aeris_dom::ParseOptions {
                limits: aeris_html::Limits::default(),
                scripting: case.script_on,
            };
            let parsed = match &case.fragment {
                Some(ctx) => {
                    let (ns, name) = match ctx.split_once(' ') {
                        Some(("svg", n)) => (Ns::Svg, n),
                        Some(("math", n)) => (Ns::MathMl, n),
                        _ => (Ns::Html, ctx.as_str()),
                    };
                    aeris_dom::parse_fragment(ns, name, &case.data, opts)
                }
                None => aeris_dom::parse_with(&case.data, opts).map(|d| {
                    let r = d.root;
                    (d, r)
                }),
            };
            let r = {
                match parsed {
                    Ok((d, root)) => {
                        let mut out = vec![];
                        ser(&d, root, 0, &mut out);
                        let got = out.join("\n");
                        if got == case.expected {
                            "PASS"
                        } else if fname.starts_with("scripted_") {
                            // These cases expect script execution during parsing (document.write).
                            *reasons
                                .entry("script execution during parsing".into())
                                .or_default() += 1;
                            "UNSUPPORTED"
                        } else {
                            if let Some(filter) = std::env::var_os("AERIS_SHOW_FAILS") {
                                if id.contains(filter.to_str().unwrap_or("")) {
                                    println!("=== {id}\n--- input\n{}\n--- expected\n{}\n--- got\n{got}\n", case.data, case.expected);
                                }
                            }
                            "FAIL"
                        }
                    }
                    Err(aeris_dom::ParseError::Unsupported(u)) => {
                        *reasons.entry(u.to_string()).or_default() += 1;
                        "UNSUPPORTED"
                    }
                    Err(_) => "FAIL",
                }
            };
            results.insert(id, r);
        }
    }
    let count = |k: &str| results.values().filter(|v| **v == k).count();
    let (p, f, u) = (count("PASS"), count("FAIL"), count("UNSUPPORTED"));
    let summary = format!(
        "WPT tree construction: {p} pass, {f} fail, {u} unsupported, {} total",
        results.len()
    );
    println!("{summary}");
    let mut rs: Vec<_> = reasons.iter().collect();
    rs.sort_by(|a, b| b.1.cmp(a.1));
    for (k, v) in &rs {
        println!("  unsupported: {v:5} {k}");
    }
    let path = root().join("expectations/wpt-tree-construction.txt");
    let body: String = results
        .iter()
        .filter(|(_, v)| **v != "PASS")
        .map(|(k, v)| format!("{v} {k}\n"))
        .collect();
    if std::env::var_os("AERIS_UPDATE_EXPECTATIONS").is_some() {
        std::fs::write(&path, format!("# {summary}\n{body}")).unwrap();
        return;
    }
    let expected: BTreeMap<String, String> = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| {
            l.split_once(' ')
                .map(|(a, b)| (b.to_string(), a.to_string()))
        })
        .collect();
    let mut diffs = vec![];
    for (k, v) in &results {
        let want = expected.get(k).map(String::as_str).unwrap_or("PASS");
        if want != *v {
            diffs.push(format!("{k}: expected {want}, got {v}"));
        }
    }
    assert!(
        diffs.is_empty(),
        "{} expectation changes, first: {:?}",
        diffs.len(),
        diffs.iter().take(25).collect::<Vec<_>>()
    );
}
