//! Forms and focus (HTML 4.10 and 6.6 subsets): focusability, form owner, form submission
//! (GET; POST with application/x-www-form-urlencoded, multipart/form-data or text/plain;
//! submitter `formaction`/`formmethod`/`formenctype` overrides; UTF-8 only), reset, and the
//! IDL attributes `value`, `checked`, `type`, `name`, `form`, plus `focus()`, `blur()`,
//! `document.activeElement`, `form.submit()` and `form.reset()`.
//! Not implemented: `method=dialog`, `accept-charset`, `target`, constraint validation,
//! `<input type=file>` (submitted as an empty value), selection APIs.
use super::*;

pub fn input_type(doc: &Document, id: NodeId) -> String {
    doc.attr(id, "type")
        .map(|t| t.trim().to_ascii_lowercase())
        .unwrap_or_else(|| "text".into())
}

fn disabled(doc: &Document, id: NodeId) -> bool {
    doc.attr(id, "disabled").is_some()
}

/// Text entry controls: textarea and text-like inputs.
pub fn is_text_control(doc: &Document, id: NodeId) -> bool {
    match doc.name(id) {
        Some("textarea") => !disabled(doc, id) && doc.attr(id, "readonly").is_none(),
        Some("input") => {
            !disabled(doc, id)
                && doc.attr(id, "readonly").is_none()
                && !matches!(
                    input_type(doc, id).as_str(),
                    "checkbox"
                        | "radio"
                        | "submit"
                        | "reset"
                        | "button"
                        | "hidden"
                        | "image"
                        | "file"
                )
        }
        _ => false,
    }
}

/// Focusable areas (HTML 6.6.2, subset).
pub fn is_focusable(doc: &Document, id: NodeId) -> bool {
    match doc.name(id) {
        Some("input") => !disabled(doc, id) && input_type(doc, id) != "hidden",
        Some("textarea" | "select" | "button") => !disabled(doc, id),
        Some("a" | "area") => doc.attr(id, "href").is_some(),
        Some(_) => doc
            .attr(id, "tabindex")
            .is_some_and(|t| t.trim().parse::<i32>().is_ok()),
        None => false,
    }
}

/// The focusable element for a click target: the target or its nearest focusable ancestor.
pub fn focus_target(doc: &Document, mut n: Option<NodeId>) -> Option<NodeId> {
    while let Some(id) = n {
        if is_focusable(doc, id) {
            return Some(id);
        }
        n = doc.node(id).and_then(|x| x.parent);
    }
    None
}

/// Next focusable element in tree order after `from` (wrapping), for Tab navigation.
pub fn next_focusable(doc: &Document, from: Option<NodeId>) -> Option<NodeId> {
    let all: Vec<NodeId> = doc
        .descendants(doc.root)
        .into_iter()
        .filter(|n| {
            is_focusable(doc, *n) && doc.attr(*n, "tabindex").map(|t| t.trim()) != Some("-1")
        })
        .collect();
    let i = from.and_then(|f| all.iter().position(|n| *n == f));
    match i {
        Some(i) => all.get(i + 1).or(all.first()).copied(),
        None => all.first().copied(),
    }
}

/// The form owner: the `form` attribute's target if it is a form, else the nearest
/// ancestor form.
pub fn form_owner(doc: &Document, id: NodeId) -> Option<NodeId> {
    if let Some(fid) = doc.attr(id, "form") {
        let fid = fid.to_string();
        return doc
            .descendants(doc.root)
            .into_iter()
            .find(|n| doc.name(*n) == Some("form") && doc.attr(*n, "id") == Some(fid.as_str()));
    }
    let mut cur = doc.node(id).and_then(|x| x.parent);
    while let Some(c) = cur {
        if doc.name(c) == Some("form") {
            return Some(c);
        }
        cur = doc.node(c).and_then(|x| x.parent);
    }
    None
}

/// Submit buttons: input type=submit/image, and button with type submit (the default).
pub fn is_submit_button(doc: &Document, id: NodeId) -> bool {
    match doc.name(id) {
        Some("input") => matches!(input_type(doc, id).as_str(), "submit" | "image"),
        Some("button") => matches!(
            doc.attr(id, "type")
                .map(|t| t.trim().to_ascii_lowercase())
                .as_deref(),
            None | Some("submit") | Some("")
        ),
        _ => false,
    }
}

fn urlencode(s: &str, out: &mut String) {
    // CRLF normalization (HTML "converting newlines").
    let norm = s
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', "\r\n");
    for b in norm.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => {
                out.push(b as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
}

/// Constructing the entry list (HTML 4.10.21.4, subset) for a form.
pub fn entry_list(
    doc: &Document,
    form: NodeId,
    submitter: Option<NodeId>,
) -> Vec<(String, String)> {
    let mut out = vec![];
    let controls: Vec<NodeId> = doc
        .descendants(doc.root)
        .into_iter()
        .filter(|n| {
            matches!(
                doc.name(*n),
                Some("input" | "select" | "textarea" | "button")
            )
        })
        .filter(|n| form_owner(doc, *n) == Some(form))
        .collect();
    for c in controls {
        let Some(name) = doc.attr(c, "name").map(String::from) else {
            continue;
        };
        if name.is_empty() || disabled(doc, c) {
            continue;
        }
        match doc.name(c) {
            Some("input") => {
                let t = input_type(doc, c);
                match t.as_str() {
                    "checkbox" | "radio" => {
                        if doc.checkedness(c) {
                            let v = doc.attr(c, "value").unwrap_or("on").to_string();
                            out.push((name, v));
                        }
                    }
                    "submit" | "button" | "reset" | "image" => {
                        if Some(c) == submitter && t == "submit" {
                            out.push((name, doc.attr(c, "value").unwrap_or("").to_string()));
                        }
                    }
                    "file" => out.push((name, String::new())),
                    _ => out.push((name, doc.control_value(c))),
                }
            }
            Some("button") => {
                if Some(c) == submitter {
                    out.push((name, doc.attr(c, "value").unwrap_or("").to_string()));
                }
            }
            _ => out.push((name, doc.control_value(c))),
        }
    }
    out
}

/// The result of submitting a form: the navigation URL and, for POST, the request body
/// with its Content-Type.
#[derive(Debug, Clone, PartialEq)]
pub struct Submission {
    pub url: String,
    pub body: Option<(String, Vec<u8>)>,
}

/// HTML "converting newlines": every CR, LF and CRLF becomes CRLF.
fn crlf(s: &str) -> String {
    s.replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', "\r\n")
}

/// Form submission (HTML 4.10.21.3 subset).
pub fn submission(
    doc: &Document,
    form: NodeId,
    submitter: Option<NodeId>,
    doc_url: &str,
) -> Result<Submission, String> {
    // The submitter's formaction/formmethod/formenctype override the form's attributes.
    let attr = |name: &str, over: &str| {
        submitter
            .and_then(|s| doc.attr(s, over))
            .or_else(|| doc.attr(form, name))
    };
    let method = attr("method", "formmethod")
        .map(|m| m.trim().to_ascii_lowercase())
        .filter(|m| matches!(m.as_str(), "get" | "post" | "dialog"))
        .unwrap_or_else(|| "get".into());
    if method == "dialog" {
        return Err("method=dialog form submission".into());
    }
    let base = url::Url::parse(doc_url).map_err(|e| e.to_string())?;
    let action = attr("action", "formaction").map(|a| a.trim()).unwrap_or("");
    let mut target = if action.is_empty() {
        base.clone()
    } else {
        base.join(action).map_err(|e| e.to_string())?
    };
    if target.scheme() == "javascript" {
        return Err("javascript: form actions".into());
    }
    let entries = entry_list(doc, form, submitter);
    let urlencoded = || {
        let mut q = String::new();
        for (i, (k, v)) in entries.iter().enumerate() {
            if i > 0 {
                q.push('&');
            }
            urlencode(k, &mut q);
            q.push('=');
            urlencode(v, &mut q);
        }
        q
    };
    if method == "get" {
        target.set_query(Some(&urlencoded()));
        return Ok(Submission {
            url: target.to_string(),
            body: None,
        });
    }
    let enctype = attr("enctype", "formenctype")
        .map(|e| e.trim().to_ascii_lowercase())
        .unwrap_or_default();
    let body = match enctype.as_str() {
        "multipart/form-data" => {
            // HTML 4.10.21.8: names are escaped (LF, CR, '"'); values are CRLF-normalized.
            // The boundary must not occur in the content.
            let escape = |n: &str| {
                crlf(n)
                    .replace('\n', "%0A")
                    .replace('\r', "%0D")
                    .replace('"', "%22")
            };
            let content: String = entries.iter().map(|(k, v)| format!("{k}{v}")).collect();
            let mut boundary = String::from("----AerisFormBoundary");
            let mut n = content.len() as u64 ^ 0x9e37_79b9_7f4a_7c15;
            while boundary.len() < 40 || content.contains(&boundary) {
                n = n
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                boundary.push_str(&format!("{:x}", n >> 40));
            }
            let mut b = String::new();
            for (k, v) in &entries {
                b.push_str(&format!(
                    "--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"\r\n\r\n{}\r\n",
                    escape(k),
                    crlf(v)
                ));
            }
            b.push_str(&format!("--{boundary}--\r\n"));
            (
                format!("multipart/form-data; boundary={boundary}"),
                b.into_bytes(),
            )
        }
        "text/plain" => {
            let mut b = String::new();
            for (k, v) in &entries {
                b.push_str(&format!("{}={}\r\n", crlf(k), crlf(v)));
            }
            ("text/plain".to_string(), b.into_bytes())
        }
        _ => (
            "application/x-www-form-urlencoded".to_string(),
            urlencoded().into_bytes(),
        ),
    };
    if body.1.len() > crate::fetch::MAX_REQUEST_BODY {
        return Err("form submission body too large".into());
    }
    Ok(Submission {
        url: target.to_string(),
        body: Some(body),
    })
}

/// Reset a form's controls to their defaults (HTML 4.10.22).
pub fn reset(doc: &mut Document, form: NodeId) {
    let controls: Vec<NodeId> = doc
        .descendants(doc.root)
        .into_iter()
        .filter(|n| matches!(doc.name(*n), Some("input" | "select" | "textarea")))
        .filter(|n| form_owner(doc, *n) == Some(form))
        .collect();
    for c in controls {
        let def = match doc.name(c) {
            Some("textarea") => doc.text_content(c),
            _ => doc.attr(c, "value").unwrap_or("").to_string(),
        };
        if doc.name(c) != Some("select") {
            doc.set_control_value(c, def);
        }
        let checked = doc.attr(c, "checked").is_some();
        doc.set_checkedness(c, checked);
    }
}

/// Check a radio button and uncheck the others in its group (same name and form owner).
pub fn check_radio(doc: &mut Document, id: NodeId) {
    let name = doc.attr(id, "name").map(String::from);
    let owner = form_owner(doc, id);
    if let Some(n) = name.filter(|n| !n.is_empty()) {
        let group: Vec<NodeId> = doc
            .descendants(doc.root)
            .into_iter()
            .filter(|r| {
                *r != id
                    && doc.name(*r) == Some("input")
                    && input_type(doc, *r) == "radio"
                    && doc.attr(*r, "name") == Some(n.as_str())
                    && form_owner(doc, *r) == owner
            })
            .collect();
        for r in group {
            doc.set_checkedness(r, false);
        }
    }
    doc.set_checkedness(id, true);
}

// ---------- bindings ----------

fn this_el(vm: &mut Vm, h: &DomHost, t: &Value) -> Result<NodeId, Abrupt> {
    this_node(vm, h, t)
}

pub(crate) fn install_forms(vm: &mut Vm, element: ObjRef, document: ObjRef) {
    accessor(
        vm,
        element,
        "value",
        |vm, t, _| {
            with_host(vm, |vm, h| {
                let id = this_el(vm, h, &t)?;
                Ok(match h.doc.name(id) {
                    Some("input" | "textarea" | "select") => js(&h.doc.control_value(id)),
                    Some("button" | "option" | "data" | "param" | "li") => {
                        js(h.doc.attr(id, "value").unwrap_or(""))
                    }
                    _ => Value::Undefined,
                })
            })
        },
        |vm, t, a| {
            let v = vm.to_string(&arg(a, 0))?;
            let v = rust_string(&v);
            with_host(vm, |vm, h| {
                let id = this_el(vm, h, &t)?;
                if matches!(h.doc.name(id), Some("input" | "textarea" | "select")) {
                    h.doc.set_control_value(id, v.clone());
                }
                Ok(Value::Undefined)
            })
        },
    );
    accessor(
        vm,
        element,
        "checked",
        |vm, t, _| {
            with_host(vm, |vm, h| {
                let id = this_el(vm, h, &t)?;
                Ok(Value::Bool(h.doc.checkedness(id)))
            })
        },
        |vm, t, a| {
            let v = vm.truthy(&arg(a, 0));
            with_host(vm, |vm, h| {
                let id = this_el(vm, h, &t)?;
                if v && input_type(&h.doc, id) == "radio" {
                    check_radio(&mut h.doc, id);
                } else {
                    h.doc.set_checkedness(id, v);
                }
                Ok(Value::Undefined)
            })
        },
    );
    getter(vm, element, "type", |vm, t, _| {
        with_host(vm, |vm, h| {
            let id = this_el(vm, h, &t)?;
            Ok(match h.doc.name(id) {
                Some("input") => js(&input_type(&h.doc, id)),
                Some("button") => js(
                    match h
                        .doc
                        .attr(id, "type")
                        .map(|s| s.trim().to_ascii_lowercase())
                        .as_deref()
                    {
                        Some("reset") => "reset",
                        Some("button") => "button",
                        _ => "submit",
                    },
                ),
                Some("select") => js(if h.doc.attr(id, "multiple").is_some() {
                    "select-multiple"
                } else {
                    "select-one"
                }),
                Some("textarea") => js("textarea"),
                _ => Value::Undefined,
            })
        })
    });
    attr_accessor(vm, element, "name");
    getter(vm, element, "form", |vm, t, _| {
        with_host(vm, |vm, h| {
            let id = this_el(vm, h, &t)?;
            if matches!(
                h.doc.name(id),
                Some("input" | "select" | "textarea" | "button" | "fieldset" | "output" | "object")
            ) {
                let f = form_owner(&h.doc, id);
                Ok(wrap_opt(vm, h, f))
            } else {
                Ok(Value::Undefined)
            }
        })
    });
    vm.define_native(
        element,
        "focus",
        |vm, t, _| {
            with_host(vm, |vm, h| {
                let id = this_el(vm, h, &t)?;
                if is_focusable(&h.doc, id) {
                    h.doc.set_focused(Some(id));
                }
                Ok(Value::Undefined)
            })
        },
        0,
    );
    vm.define_native(
        element,
        "blur",
        |vm, t, _| {
            with_host(vm, |vm, h| {
                let id = this_el(vm, h, &t)?;
                if h.doc.focused == Some(id) {
                    h.doc.set_focused(None);
                }
                Ok(Value::Undefined)
            })
        },
        0,
    );
    vm.define_native(
        element,
        "submit",
        |vm, t, _| {
            with_host(vm, |vm, h| {
                let id = this_el(vm, h, &t)?;
                if h.doc.name(id) != Some("form") {
                    return Ok(Value::Undefined);
                }
                match submission(&h.doc, id, None, &h.url) {
                    Ok(sub) => {
                        h.navigation = Some(sub.url);
                        h.navigation_body = sub.body;
                    }
                    Err(e) => {
                        if !h.unsupported.contains(&e) {
                            h.unsupported.push(e);
                        }
                    }
                }
                Ok(Value::Undefined)
            })
        },
        0,
    );
    vm.define_native(
        element,
        "reset",
        |vm, t, _| {
            with_host(vm, |vm, h| {
                let id = this_el(vm, h, &t)?;
                if h.doc.name(id) == Some("form") {
                    reset(&mut h.doc, id);
                }
                Ok(Value::Undefined)
            })
        },
        0,
    );
    getter(vm, document, "activeElement", |vm, _, _| {
        with_host(vm, |vm, h| {
            let f = h.doc.focused.or_else(|| h.doc.find_first("body"));
            Ok(wrap_opt(vm, h, f))
        })
    });
}
