//! html5lib-tests tokenizer conformance (pinned revision in tests/upstream/html5lib-tests).
//! Parse-error lists are not compared (the tokenizer does not report errors).
//! Results must equal tests/expectations/html5lib-tokenizer.txt; set
//! AERIS_UPDATE_EXPECTATIONS=1 to rewrite it after reviewing the change.
use aeris_html::{tokenize_with, Limits, Options, State, Token};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests")
}

fn unescape(s: &str) -> Option<String> {
    let mut units: Vec<u16> = vec![];
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\\' && it.peek() == Some(&'u') {
            it.next();
            let h: String = (0..4).filter_map(|_| it.next()).collect();
            units.push(u16::from_str_radix(&h, 16).ok()?);
        } else {
            let mut b = [0u16; 2];
            units.extend_from_slice(c.encode_utf16(&mut b));
        }
    }
    String::from_utf16(&units).ok()
}

fn state_of(s: &str) -> Option<State> {
    Some(match s {
        "Data state" => State::Data,
        "PLAINTEXT state" => State::Plaintext,
        "RCDATA state" => State::Rcdata,
        "RAWTEXT state" => State::Rawtext,
        "Script data state" => State::ScriptData,
        "CDATA section state" => State::CdataSection,
        _ => return None,
    })
}

fn to_json(toks: &[Token]) -> Vec<Value> {
    let mut out: Vec<Value> = vec![];
    for t in toks {
        let v = match t {
            Token::Text(s) => {
                if let Some(Value::Array(last)) = out.last_mut() {
                    if last[0] == "Character" {
                        let prev = last[1].as_str().unwrap().to_string();
                        last[1] = Value::String(prev + s);
                        continue;
                    }
                }
                json!(["Character", s])
            }
            Token::Comment(c) => json!(["Comment", c]),
            Token::ProcessingInstruction { target, data } => {
                json!(["ProcessingInstruction", target, data])
            }
            Token::EndTag(n) => json!(["EndTag", n]),
            Token::StartTag {
                name,
                attrs,
                self_closing,
            } => {
                let mut m = serde_json::Map::new();
                for (k, v) in attrs {
                    m.insert(k.clone(), Value::String(v.clone()));
                }
                if *self_closing {
                    json!(["StartTag", name, m, true])
                } else {
                    json!(["StartTag", name, m])
                }
            }
            Token::Doctype {
                name,
                public_id,
                system_id,
                force_quirks,
            } => json!(["DOCTYPE", name, public_id, system_id, !force_quirks]),
        };
        out.push(v);
    }
    out
}

fn unescape_value(v: &Value) -> Option<Value> {
    Some(match v {
        Value::String(s) => Value::String(unescape(s)?),
        Value::Array(a) => Value::Array(a.iter().map(unescape_value).collect::<Option<_>>()?),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, v)| Some((unescape(k)?, unescape_value(v)?)))
                .collect::<Option<_>>()?,
        ),
        v => v.clone(),
    })
}

fn merge_chars(v: Vec<Value>) -> Vec<Value> {
    let mut out: Vec<Value> = vec![];
    for t in v {
        if let (Some(Value::Array(last)), Value::Array(cur)) = (out.last_mut(), &t) {
            if last[0] == "Character" && cur[0] == "Character" {
                let s = last[1].as_str().unwrap().to_string() + cur[1].as_str().unwrap();
                last[1] = Value::String(s);
                continue;
            }
        }
        out.push(t);
    }
    out
}

#[test]
fn html5lib_tokenizer_conformance() {
    let dir = root().join("upstream/html5lib-tests/tokenizer");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .expect("pinned html5lib-tests present")
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "test"))
        .collect();
    files.sort();
    let (mut pass, mut fail, mut unrep) = (0, 0, 0);
    let mut failures = BTreeSet::new();
    for f in files {
        let fname = f.file_name().unwrap().to_string_lossy().to_string();
        let data: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        let Some(tests) = data.get("tests").and_then(|t| t.as_array()) else {
            continue;
        };
        for (i, t) in tests.iter().enumerate() {
            let double = t
                .get("doubleEscaped")
                .and_then(|d| d.as_bool())
                .unwrap_or(false);
            let raw_in = t["input"].as_str().unwrap();
            let input = if double {
                unescape(raw_in)
            } else {
                Some(raw_in.to_string())
            };
            let expected = if double {
                unescape_value(&t["output"])
            } else {
                Some(t["output"].clone())
            };
            let states: Vec<String> = t
                .get("initialStates")
                .and_then(|s| s.as_array())
                .map(|a| a.iter().map(|s| s.as_str().unwrap().to_string()).collect())
                .unwrap_or_else(|| vec!["Data state".into()]);
            for st in states {
                let id = format!("{fname}#{i}#{st}");
                let (Some(input), Some(expected)) = (input.clone(), expected.clone()) else {
                    unrep += 1; // lone surrogates cannot be represented in a Rust &str input
                    continue;
                };
                let opts = Options {
                    initial: state_of(&st),
                    last_start_tag: t
                        .get("lastStartTag")
                        .and_then(|s| s.as_str())
                        .map(String::from),
                    auto_raw_text: false,
                    cdata_allowed: false,
                };
                let ok = match tokenize_with(&input, Limits::default(), &opts) {
                    Ok(toks) => to_json(&toks) == merge_chars(expected.as_array().unwrap().clone()),
                    Err(_) => false,
                };
                if ok {
                    pass += 1;
                } else {
                    fail += 1;
                    failures.insert(id);
                }
            }
        }
    }
    let total = pass + fail + unrep;
    println!("html5lib tokenizer: {pass} pass, {fail} fail, {unrep} unrepresentable (lone surrogates), {total} total");
    let exp_path = root().join("expectations/html5lib-tokenizer.txt");
    let body: String = failures.iter().map(|f| format!("FAIL {f}\n")).collect();
    let header = format!("# html5lib tokenizer expected failures. Summary: {pass} pass, {fail} fail, {unrep} unrepresentable, {total} total\n");
    if std::env::var_os("AERIS_UPDATE_EXPECTATIONS").is_some() {
        std::fs::write(&exp_path, header + &body).unwrap();
        return;
    }
    let expected: BTreeSet<String> = std::fs::read_to_string(&exp_path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.strip_prefix("FAIL ").map(String::from))
        .collect();
    let newly_failing: Vec<_> = failures.difference(&expected).collect();
    let newly_passing: Vec<_> = expected.difference(&failures).collect();
    assert!(
        newly_failing.is_empty() && newly_passing.is_empty(),
        "expectation mismatch.\nnewly failing ({}): {:?}\nnewly passing ({}): {:?}",
        newly_failing.len(),
        newly_failing.iter().take(20).collect::<Vec<_>>(),
        newly_passing.len(),
        newly_passing.iter().take(20).collect::<Vec<_>>()
    );
}
