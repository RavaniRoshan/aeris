//! `fetch()` (Fetch Standard subset), `Response` and `Headers`.
//! The request is performed synchronously by the embedder ([`PageLoader::fetch`], which
//! applies the network policy, same-origin/CORS checks and header filtering); the returned
//! promise settles asynchronously (promise jobs). Supported: any non-forbidden method
//! (standard names normalized), string request bodies (default Content-Type
//! `text/plain;charset=UTF-8`), a `Content-Type` request header (plain-object or array
//! `headers`), string/URL input, `Response.status/ok/statusText/url/redirected/type/headers/
//! bodyUsed`, `text()`, `json()`, `Headers.get/has/forEach`. Not supported (explicit
//! rejections): other request headers, non-string bodies (Blob, FormData, URLSearchParams,
//! buffers), `Request` objects as input, `arrayBuffer()`/`blob()`/`formData()`, streaming
//! bodies, AbortSignal. Cross-origin requests that need a CORS preflight are rejected by the
//! browser.
use super::*;
use aeris_js::builtins_promise::{fulfill_promise, new_promise, reject_promise};

const TAG_RESPONSE: u32 = 6;
const TAG_HEADERS: u32 = 7;
const TAG_ABORT_CONTROLLER: u32 = 13;
const TAG_ABORT_SIGNAL: u32 = 14;
const TAG_URL_SEARCH_PARAMS: u32 = 15;
// AbortSignal slots
const AS_ABORTED: usize = 0;
const AS_REASON: usize = 1;
const AS_CONTROLLER: usize = 2;
// Response slots
const R_BODY: usize = 0;
const R_USED: usize = 1;

fn protos(vm: &mut Vm) -> (ObjRef, ObjRef) {
    let g = Value::Obj(vm.global);
    let get = |vm: &mut Vm, n: &str| -> ObjRef {
        let c = vm.get(&g, &key(n)).unwrap_or(Value::Undefined);
        match vm.get(&c, &key("prototype")) {
            Ok(Value::Obj(p)) => p,
            _ => vm.intr.object_proto,
        }
    };
    (get(vm, "Response"), get(vm, "Headers"))
}

fn rejected(vm: &mut Vm, reason: Value) -> Value {
    let p = new_promise(vm);
    reject_promise(vm, p, reason);
    Value::Obj(p)
}

fn fulfilled(vm: &mut Vm, v: Value) -> Value {
    let p = new_promise(vm);
    fulfill_promise(vm, p, v);
    Value::Obj(p)
}

fn type_err_value(vm: &mut Vm, m: &str) -> Value {
    match vm.error("TypeError", m.to_string()) {
        Abrupt::Throw(v) => v,
        Abrupt::Terminate(_) => Value::Undefined,
    }
}

fn do_fetch(vm: &mut Vm, _t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let input = arg(a, 0);
    if let Value::Obj(o) = &input {
        if matches!(vm.heap.get(*o).kind, Kind::Host { .. }) {
            let e = type_err_value(vm, "fetch: Request objects are not supported");
            return Ok(rejected(vm, e));
        }
    }
    let url = vm.to_string(&input)?;
    let url = rust_string(&url);
    let init = arg(a, 1);
    let mut method = "GET".to_string();
    let mut body: Option<Vec<u8>> = None;
    let mut content_type: Option<String> = None;
    if let Value::Obj(_) = init {
        let m = vm.get(&init, &key("method"))?;
        if !matches!(m, Value::Undefined) {
            let m = vm.to_string(&m)?;
            method = rust_string(&m);
        }
        let b = vm.get(&init, &key("body"))?;
        match b {
            Value::Undefined | Value::Null => {}
            Value::Str(s) => body = Some(rust_string(&s).into_bytes()),
            _ => {
                let e = type_err_value(
                    vm,
                    "fetch: body of this type is not supported (strings only)",
                );
                return Ok(rejected(vm, e));
            }
        }
        let sig = vm.get(&init, &key("signal"))?;
        if matches!(sig, Value::Obj(_)) && signal_aborted(vm, &sig) {
            let e = abort_reason_value(vm, &sig);
            return Ok(rejected(vm, e));
        }
        let hs = vm.get(&init, &key("headers"))?;
        if let Value::Obj(o) = hs {
            for (name, value) in header_pairs(vm, o)? {
                if name == "content-type" {
                    content_type = Some(value);
                } else {
                    let e = type_err_value(
                        vm,
                        &format!("fetch: request header {name} is not supported"),
                    );
                    return Ok(rejected(vm, e));
                }
            }
        }
    }
    // Fetch "Request constructor": method must be a token and not forbidden; standard
    // methods are normalized to upper case; GET/HEAD cannot have a body.
    let tchar = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c);
    if method.is_empty() || !method.chars().all(tchar) {
        let e = type_err_value(vm, &format!("fetch: invalid method {method:?}"));
        return Ok(rejected(vm, e));
    }
    let up = method.to_ascii_uppercase();
    if matches!(up.as_str(), "CONNECT" | "TRACE" | "TRACK") {
        let e = type_err_value(vm, &format!("fetch: forbidden method {up}"));
        return Ok(rejected(vm, e));
    }
    if matches!(
        up.as_str(),
        "DELETE" | "GET" | "HEAD" | "OPTIONS" | "POST" | "PUT"
    ) {
        method = up;
    }
    if body.is_some() && matches!(method.as_str(), "GET" | "HEAD") {
        let e = type_err_value(vm, "fetch: a GET or HEAD request cannot have a body");
        return Ok(rejected(vm, e));
    }
    if body.as_ref().is_some_and(|b| b.len() > MAX_REQUEST_BODY) {
        let e = type_err_value(vm, "fetch: request body too large");
        return Ok(rejected(vm, e));
    }
    if content_type
        .as_ref()
        .is_some_and(|c| c.contains(['\r', '\n']))
    {
        let e = type_err_value(vm, "fetch: invalid Content-Type");
        return Ok(rejected(vm, e));
    }
    let ct = match (&body, content_type) {
        (Some(_), None) => "text/plain;charset=UTF-8".to_string(),
        (_, Some(c)) => c,
        (None, None) => String::new(),
    };
    let r = with_host(vm, |_, h| {
        let base = url::Url::parse(&h.url).ok();
        let abs = match &base {
            Some(b) => b.join(url.trim()),
            None => url::Url::parse(url.trim()),
        };
        Ok(match abs {
            Ok(u) if matches!(u.scheme(), "http" | "https" | "data") => h.loader.fetch(
                u.as_str(),
                &method,
                body.as_deref().map(|b| (ct.as_str(), b)),
            ),
            Ok(u) => Err(format!("URL scheme {} is not supported", u.scheme())),
            Err(e) => Err(format!("invalid URL: {e}")),
        })
    })?;
    match r {
        Ok(resp) => {
            let v = response_object(vm, resp, method == "HEAD");
            Ok(fulfilled(vm, v))
        }
        Err(m) => {
            let e = type_err_value(vm, &format!("Failed to fetch: {m}"));
            Ok(rejected(vm, e))
        }
    }
}

/// Upper bound for request bodies (they cross the renderer IPC channel).
pub const MAX_REQUEST_BODY: usize = 4 << 20;

/// Name/value pairs of a `HeadersInit` (record or sequence of pairs); names lower-cased.
fn header_pairs(vm: &mut Vm, o: ObjRef) -> Result<Vec<(String, String)>, Abrupt> {
    let mut out = vec![];
    let ov = Value::Obj(o);
    if matches!(vm.heap.get(o).kind, Kind::Array(_)) {
        let n = vm.get(&ov, &key("length"))?;
        let n = vm.to_number(&n)? as usize;
        for i in 0..n.min(256) {
            let pair = vm.get(&ov, &key(&i.to_string()))?;
            let k = vm.get(&pair, &key("0"))?;
            let v = vm.get(&pair, &key("1"))?;
            let (k, v) = (vm.to_string(&k)?, vm.to_string(&v)?);
            out.push((rust_string(&k).to_ascii_lowercase(), rust_string(&v)));
        }
        return Ok(out);
    }
    // Own enumerable string keys (record<ByteString, ByteString>).
    let names: Vec<String> = vm
        .heap
        .get(o)
        .props
        .keys()
        .filter(|(_, f)| f & aeris_js::vm::ENUMERABLE != 0)
        .filter_map(|(k, _)| k.as_str().map(String::from_utf16_lossy))
        .take(256)
        .collect();
    for name in names {
        let v = vm.get(&ov, &key(&name))?;
        let v = vm.to_string(&v)?;
        out.push((name.to_ascii_lowercase(), rust_string(&v)));
    }
    Ok(out)
}

fn response_object(vm: &mut Vm, r: FetchResponse, head: bool) -> Value {
    let (rp, hp) = protos(vm);
    let body = if head {
        String::new()
    } else {
        String::from_utf8_lossy(&r.body).into_owned()
    };
    let mut pairs = vec![];
    for (k, v) in &r.headers {
        let pair = array_of(vm, vec![js(&k.to_ascii_lowercase()), js(v)]);
        pairs.push(pair);
    }
    let list = array_of(vm, pairs);
    let headers = vm.alloc(
        Some(hp),
        Kind::Host {
            tag: TAG_HEADERS,
            data: 0,
            slots: vec![list],
        },
    );
    let o = vm.alloc(
        Some(rp),
        Kind::Host {
            tag: TAG_RESPONSE,
            data: 0,
            slots: vec![js(&body), Value::Bool(false)],
        },
    );
    let props: Vec<(&str, Value)> = vec![
        ("status", Value::Num(r.status as f64)),
        ("ok", Value::Bool((200..300).contains(&r.status))),
        ("statusText", js(&r.status_text)),
        ("url", js(&r.url)),
        ("redirected", Value::Bool(r.redirected)),
        ("type", js(r.kind)),
        ("headers", Value::Obj(headers)),
    ];
    for (k, v) in props {
        vm.heap.get_mut(o).props.set(key(k), v, DEFAULT_FLAGS);
    }
    Value::Obj(o)
}

fn take_body(vm: &mut Vm, t: &Value) -> Result<Result<Value, Value>, Abrupt> {
    let Value::Obj(o) = t else {
        return Ok(Err(type_err_value(vm, "Illegal invocation")));
    };
    let o = *o;
    let Kind::Host {
        tag: TAG_RESPONSE,
        slots,
        ..
    } = &mut vm.heap.get_mut(o).kind
    else {
        return Ok(Err(type_err_value(vm, "Illegal invocation")));
    };
    if matches!(slots[R_USED], Value::Bool(true)) {
        return Ok(Err(type_err_value(vm, "body stream already read")));
    }
    slots[R_USED] = Value::Bool(true);
    Ok(Ok(slots[R_BODY].clone()))
}

fn headers_list(vm: &mut Vm, t: &Value) -> Result<Vec<(String, Value)>, Abrupt> {
    let list = match t {
        Value::Obj(o) => match &vm.heap.get(*o).kind {
            Kind::Host {
                tag: TAG_HEADERS,
                slots,
                ..
            } => slots[0].clone(),
            _ => return Err(type_error(vm, "Illegal invocation")),
        },
        _ => return Err(type_error(vm, "Illegal invocation")),
    };
    let n = vm.get(&list, &key("length"))?;
    let n = vm.to_number(&n)? as usize;
    let mut out = vec![];
    for i in 0..n {
        let pair = vm.get(&list, &key(&i.to_string()))?;
        let k = vm.get(&pair, &key("0"))?;
        let v = vm.get(&pair, &key("1"))?;
        let k = vm.to_string(&k)?;
        out.push((rust_string(&k), v));
    }
    Ok(out)
}

pub(crate) fn install_fetch(vm: &mut Vm) {
    let op = vm.intr.object_proto;
    let response = vm.alloc(Some(op), Kind::Ordinary);
    let headers = vm.alloc(Some(op), Kind::Ordinary);
    vm.host_roots.push(response);
    vm.host_roots.push(headers);
    interface(vm, "Response", response, illegal_ctor);
    interface(vm, "Headers", headers, illegal_ctor);
    install_abort(vm);
    install_url_search_params(vm);
    let g = vm.global;
    vm.define_native(g, "fetch", do_fetch, 1);
    getter(vm, response, "bodyUsed", |vm, t, _| {
        Ok(match t {
            Value::Obj(o) => match &vm.heap.get(o).kind {
                Kind::Host {
                    tag: TAG_RESPONSE,
                    slots,
                    ..
                } => slots[R_USED].clone(),
                _ => Value::Undefined,
            },
            _ => Value::Undefined,
        })
    });
    vm.define_native(
        response,
        "text",
        |vm, t, _| {
            Ok(match take_body(vm, &t)? {
                Ok(b) => fulfilled(vm, b),
                Err(e) => rejected(vm, e),
            })
        },
        0,
    );
    vm.define_native(
        response,
        "json",
        |vm, t, _| {
            let b = match take_body(vm, &t)? {
                Ok(b) => b,
                Err(e) => return Ok(rejected(vm, e)),
            };
            let g = Value::Obj(vm.global);
            let json = vm.get(&g, &key("JSON"))?;
            let parse = vm.get(&json, &key("parse"))?;
            Ok(match vm.call(&parse, json, &[b]) {
                Ok(v) => fulfilled(vm, v),
                Err(Abrupt::Throw(e)) => rejected(vm, e),
                Err(t) => return Err(t),
            })
        },
        0,
    );
    for name in ["arrayBuffer", "blob", "formData"] {
        vm.define_native(
            response,
            name,
            |vm, _, _| {
                let e = match vm.error(
                    "NotSupportedError",
                    "this body reader is not supported".into(),
                ) {
                    Abrupt::Throw(v) => v,
                    t => return Err(t),
                };
                Ok(rejected(vm, e))
            },
            0,
        );
    }
    vm.define_native(
        headers,
        "get",
        |vm, t, a| {
            let n = vm.to_string(&arg(a, 0))?;
            let n = rust_string(&n).to_ascii_lowercase();
            let vals: Vec<String> = headers_list(vm, &t)?
                .into_iter()
                .filter(|(k, _)| *k == n)
                .map(|(_, v)| match v {
                    Value::Str(s) => rust_string(&s),
                    _ => String::new(),
                })
                .collect();
            Ok(if vals.is_empty() {
                Value::Null
            } else {
                js(&vals.join(", "))
            })
        },
        1,
    );
    vm.define_native(
        headers,
        "has",
        |vm, t, a| {
            let n = vm.to_string(&arg(a, 0))?;
            let n = rust_string(&n).to_ascii_lowercase();
            Ok(Value::Bool(
                headers_list(vm, &t)?.iter().any(|(k, _)| *k == n),
            ))
        },
        1,
    );
    vm.define_native(
        headers,
        "forEach",
        |vm, t, a| {
            let cb = arg(a, 0);
            for (k, v) in headers_list(vm, &t)? {
                vm.call(&cb, Value::Undefined, &[v, js(&k), t.clone()])?;
            }
            Ok(Value::Undefined)
        },
        1,
    );
}

// ---------- AbortController / AbortSignal ----------

fn signal_aborted(vm: &mut Vm, sig: &Value) -> bool {
    match host_tag(vm, sig) {
        Some((TAG_ABORT_SIGNAL, _, o)) => matches!(ev_slot(vm, o, AS_ABORTED), Value::Bool(true)),
        _ => false,
    }
}

fn abort_reason_value(vm: &mut Vm, sig: &Value) -> Value {
    match host_tag(vm, sig) {
        Some((TAG_ABORT_SIGNAL, _, o)) => {
            let v = ev_slot(vm, o, AS_REASON);
            if matches!(v, Value::Undefined) {
                // DOMException AbortError (name only; message matches browsers).
                let e = vm.alloc(Some(vm.intr.error_proto), Kind::Error);
                vm.heap
                    .get_mut(e)
                    .props
                    .set(key("name"), js("AbortError"), HIDDEN);
                vm.heap.get_mut(e).props.set(
                    key("message"),
                    js("The operation was aborted"),
                    HIDDEN,
                );
                Value::Obj(e)
            } else {
                v
            }
        }
        _ => Value::Undefined,
    }
}

fn install_abort(vm: &mut Vm) {
    let op = vm.intr.object_proto;
    let signal_proto = vm.alloc(Some(op), Kind::Ordinary);
    let controller_proto = vm.alloc(Some(op), Kind::Ordinary);
    vm.host_roots.push(signal_proto);
    vm.host_roots.push(controller_proto);
    // AbortSignal: aborted, reason, throwIfAborted(), addEventListener (EventTarget-ish via slots)
    getter(vm, signal_proto, "aborted", |vm, t, _| {
        match host_tag(vm, &t) {
            Some((TAG_ABORT_SIGNAL, _, o)) => Ok(ev_slot(vm, o, AS_ABORTED)),
            _ => Err(type_error(vm, "Illegal invocation: not an AbortSignal")),
        }
    });
    getter(vm, signal_proto, "reason", |vm, t, _| {
        match host_tag(vm, &t) {
            Some((TAG_ABORT_SIGNAL, _, o)) => Ok(abort_reason_value(vm, &Value::Obj(o))),
            _ => Err(type_error(vm, "Illegal invocation: not an AbortSignal")),
        }
    });
    vm.define_native(
        signal_proto,
        "throwIfAborted",
        |vm, t, _| match host_tag(vm, &t) {
            Some((TAG_ABORT_SIGNAL, _, o)) => {
                if matches!(ev_slot(vm, o, AS_ABORTED), Value::Bool(true)) {
                    Err(Abrupt::Throw(abort_reason_value(vm, &Value::Obj(o))))
                } else {
                    Ok(Value::Undefined)
                }
            }
            _ => Err(type_error(vm, "Illegal invocation: not an AbortSignal")),
        },
        0,
    );
    vm.define_native(signal_proto, "addEventListener", signal_add_listener, 2);
    vm.define_native(
        signal_proto,
        "removeEventListener",
        signal_remove_listener,
        2,
    );
    // AbortSignal.abort(reason?) static
    let sig_ctor_holder = vm.alloc(Some(op), Kind::Ordinary);
    let _ = sig_ctor_holder;
    interface(vm, "AbortSignal", signal_proto, signal_ctor);
    // AbortController: signal getter + abort(reason?)
    getter(vm, controller_proto, "signal", |vm, t, _| {
        match host_tag(vm, &t) {
            Some((TAG_ABORT_CONTROLLER, _, o)) => Ok(ev_slot(vm, o, 0)),
            _ => Err(type_error(vm, "Illegal invocation: not an AbortController")),
        }
    });
    vm.define_native(controller_proto, "abort", controller_abort, 0);
    interface(vm, "AbortController", controller_proto, controller_ctor);
}

fn signal_ctor(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    // AbortSignal() direct construction is illegal in browsers; abort() static exists on the interface.
    let _ = (t, a);
    Err(type_error(vm, "Illegal constructor"))
}

fn controller_ctor(vm: &mut Vm, t: Value, _a: &[Value]) -> Result<Value, Abrupt> {
    if !vm.constructing {
        return Err(type_error(
            vm,
            "Failed to construct 'AbortController': Please use the 'new' operator",
        ));
    }
    let Value::Obj(o) = t else { unreachable!() };
    let proto = match &vm.heap.get(o).kind {
        Kind::Ordinary => vm.heap.get(o).proto,
        _ => None,
    };
    let _ = proto;
    let sig_proto = {
        let g = Value::Obj(vm.global);
        match vm.get(&g, &key("AbortSignal")) {
            Ok(c) => match vm.get(&c, &key("prototype")) {
                Ok(Value::Obj(p)) => p,
                _ => vm.intr.object_proto,
            },
            _ => vm.intr.object_proto,
        }
    };
    let sig = vm.alloc(
        Some(sig_proto),
        Kind::Host {
            tag: TAG_ABORT_SIGNAL,
            data: 0,
            slots: vec![Value::Bool(false), Value::Undefined, Value::Null],
        },
    );
    vm.host_roots.push(sig);
    vm.heap.get_mut(o).kind = Kind::Host {
        tag: TAG_ABORT_CONTROLLER,
        data: 0,
        slots: vec![Value::Obj(sig)],
    };
    vm.heap
        .get_mut(sig)
        .props
        .set(key("__controller"), Value::Obj(o), HIDDEN);
    if let Kind::Host { slots, .. } = &mut vm.heap.get_mut(sig).kind {
        slots[AS_CONTROLLER] = Value::Obj(o);
    }
    Ok(Value::Obj(o))
}

fn controller_abort(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let o = match host_tag(vm, &t) {
        Some((TAG_ABORT_CONTROLLER, _, o)) => o,
        _ => return Err(type_error(vm, "Illegal invocation: not an AbortController")),
    };
    let sig = ev_slot(vm, o, 0);
    let Value::Obj(so) = sig else {
        return Ok(Value::Undefined);
    };
    if matches!(ev_slot(vm, so, AS_ABORTED), Value::Bool(true)) {
        return Ok(Value::Undefined);
    }
    let reason = arg(a, 0);
    let reason = if matches!(reason, Value::Undefined) {
        let e = vm.alloc(Some(vm.intr.error_proto), Kind::Error);
        vm.heap
            .get_mut(e)
            .props
            .set(key("name"), js("AbortError"), HIDDEN);
        vm.heap
            .get_mut(e)
            .props
            .set(key("message"), js("The operation was aborted"), HIDDEN);
        Value::Obj(e)
    } else {
        reason
    };
    if let Kind::Host { slots, .. } = &mut vm.heap.get_mut(so).kind {
        slots[AS_ABORTED] = Value::Bool(true);
        slots[AS_REASON] = reason;
    }
    // Fire queued abort listeners (slots beyond AS_CONTROLLER hold listener triples).
    let listeners: Vec<Value> = match &vm.heap.get(so).kind {
        Kind::Host { slots, .. } => slots.iter().skip(3).cloned().collect(),
        _ => vec![],
    };
    let ev = new_abort_event(vm);
    let base = vm.temp_roots.len();
    vm.temp_roots.push(ev.clone());
    vm.temp_roots.push(sig.clone());
    let mut i = 0;
    while i + 1 < listeners.len() {
        let cb = listeners[i].clone();
        let _ty = listeners[i + 1].clone();
        if vm.is_callable(&cb) {
            let _ = vm.call(&cb, sig.clone(), std::slice::from_ref(&ev));
        } else if let Ok(f) = vm.get(&cb, &key("handleEvent")) {
            if vm.is_callable(&f) {
                let _ = vm.call(&f, cb.clone(), std::slice::from_ref(&ev));
            }
        }
        i += 2;
    }
    vm.temp_roots.truncate(base);
    Ok(Value::Undefined)
}

fn new_abort_event(vm: &mut Vm) -> Value {
    let proto = {
        let g = Value::Obj(vm.global);
        match vm.get(&g, &key("Event")) {
            Ok(c) => match vm.get(&c, &key("prototype")) {
                Ok(Value::Obj(p)) => p,
                _ => vm.intr.object_proto,
            },
            _ => vm.intr.object_proto,
        }
    };
    let o = vm.alloc(Some(proto), Kind::Ordinary);
    vm.heap
        .get_mut(o)
        .props
        .set(key("type"), js("abort"), DEFAULT_FLAGS);
    vm.heap
        .get_mut(o)
        .props
        .set(key("bubbles"), Value::Bool(false), DEFAULT_FLAGS);
    vm.heap
        .get_mut(o)
        .props
        .set(key("cancelable"), Value::Bool(false), DEFAULT_FLAGS);
    Value::Obj(o)
}

fn signal_add_listener(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let o = match host_tag(vm, &t) {
        Some((TAG_ABORT_SIGNAL, _, o)) => o,
        _ => return Err(type_error(vm, "Illegal invocation: not an AbortSignal")),
    };
    let ty = vm.to_string(&arg(a, 0))?;
    if !rust_string(&ty).eq_ignore_ascii_case("abort") {
        return Ok(Value::Undefined);
    }
    let cb = arg(a, 1);
    if matches!(cb, Value::Obj(_)) {
        let slots = slots_mut(vm, o);
        while slots.len() < 3 {
            slots.push(Value::Undefined);
        }
        slots.push(cb);
        slots.push(Value::Str(ty));
    }
    Ok(Value::Undefined)
}

fn signal_remove_listener(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let o = match host_tag(vm, &t) {
        Some((TAG_ABORT_SIGNAL, _, o)) => o,
        _ => return Err(type_error(vm, "Illegal invocation: not an AbortSignal")),
    };
    let cb = arg(a, 1);
    let slots = slots_mut(vm, o);
    let mut i = 3;
    while i + 1 < slots.len() {
        if slots[i] == cb {
            slots.drain(i..i + 2);
            break;
        }
        i += 2;
    }
    Ok(Value::Undefined)
}

// ---------- URLSearchParams ----------

fn usp_pairs(vm: &mut Vm, o: ObjRef) -> Vec<(String, String)> {
    match &vm.heap.get(o).kind {
        Kind::Host { slots, .. } => slots
            .iter()
            .filter_map(|v| {
                if let Value::Obj(arr) = v {
                    let items = match &vm.heap.get(*arr).kind {
                        Kind::Array(v) => v.clone(),
                        _ => vec![],
                    };
                    if items.len() == 2 {
                        return Some((
                            match &items[0] {
                                Value::Str(x) => rust_string(x),
                                v => format!("{v:?}"),
                            },
                            match &items[1] {
                                Value::Str(x) => rust_string(x),
                                v => format!("{v:?}"),
                            },
                        ));
                    }
                }
                None
            })
            .collect(),
        _ => vec![],
    }
}

fn usp_encode(s: &str) -> String {
    let mut out = String::new();
    for &b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'*' => {
                out.push(b as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn usp_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
                match u8::from_str_radix(hex, 16) {
                    Ok(v) => {
                        out.push(v);
                        i += 3;
                    }
                    Err(_) => {
                        out.push(b'%');
                        i += 1;
                    }
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn install_url_search_params(vm: &mut Vm) {
    let op = vm.intr.object_proto;
    let proto = vm.alloc(Some(op), Kind::Ordinary);
    vm.host_roots.push(proto);
    interface(vm, "URLSearchParams", proto, usp_ctor);
    vm.define_native(proto, "append", usp_append, 2);
    vm.define_native(proto, "get", usp_get, 1);
    vm.define_native(proto, "getAll", usp_get_all, 1);
    vm.define_native(proto, "has", usp_has, 1);
    vm.define_native(proto, "set", usp_set, 2);
    vm.define_native(proto, "delete", usp_delete, 1);
    vm.define_native(proto, "toString", usp_tostring, 0);
    vm.define_native(proto, "forEach", usp_foreach, 1);
    vm.define_native(proto, "keys", usp_keys, 0);
    vm.define_native(proto, "values", usp_values, 0);
    vm.define_native(proto, "entries", usp_entries, 0);
    let iter_fn = vm.native("@@iterator", usp_entries, 0, false);
    vm.heap
        .get_mut(proto)
        .props
        .set(key("@@iterator"), Value::Obj(iter_fn), DEFAULT_FLAGS);
}

fn usp_this(vm: &mut Vm, t: &Value) -> Result<ObjRef, Abrupt> {
    match host_tag(vm, t) {
        Some((TAG_URL_SEARCH_PARAMS, _, o)) => Ok(o),
        _ => Err(type_error(vm, "Illegal invocation: not a URLSearchParams")),
    }
}

fn usp_ctor(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let Value::Obj(o) = t else { unreachable!() };
    let mut pairs: Vec<(String, String)> = vec![];
    match arg(a, 0) {
        Value::Undefined | Value::Null => {}
        v @ Value::Obj(_) => {
            // Sequence of pairs / record / another URLSearchParams.
            if let Kind::Array(items) = &vm
                .heap
                .get(match v {
                    Value::Obj(x) => x,
                    _ => unreachable!(),
                })
                .kind
            {
                for it in items.clone() {
                    // each pair: [k, v]
                    let iv = vm.to_string(&it)?;
                    let _ = iv;
                    if let Value::Obj(po) = it {
                        let pv = vm.get(&Value::Obj(po), &key("0"))?;
                        let pvv = vm.get(&Value::Obj(po), &key("1"))?;
                        pairs.push((
                            rust_string(&vm.to_string(&pv)?),
                            rust_string(&vm.to_string(&pvv)?),
                        ));
                    }
                }
            } else {
                if let Value::Obj(oo) = v {
                    for k in vm.own_keys(oo) {
                        let ks = rust_string(&k);
                        let val = vm.get(&v, &key(&ks))?;
                        pairs.push((ks, rust_string(&vm.to_string(&val)?)));
                    }
                }
            }
        }
        v => {
            let s = rust_string(&vm.to_string(&v)?);
            let s = s.strip_prefix('?').unwrap_or(&s).to_string();
            if !s.is_empty() {
                for part in s.split('&') {
                    if part.is_empty() {
                        continue;
                    }
                    let (k, val) = part.split_once('=').unwrap_or((part, ""));
                    pairs.push((usp_decode(k), usp_decode(val)));
                }
            }
        }
    }
    let slots: Vec<Value> = pairs
        .iter()
        .map(|(k, v)| {
            let arr = vm.new_array(vec![js(k), js(v)]);
            Value::Obj(arr)
        })
        .collect();
    vm.heap.get_mut(o).kind = Kind::Host {
        tag: TAG_URL_SEARCH_PARAMS,
        data: 0,
        slots,
    };
    vm.host_roots.push(o);
    Ok(Value::Obj(o))
}

fn usp_save(vm: &mut Vm, o: ObjRef, pairs: &[(String, String)]) {
    let base = vm.temp_roots.len();
    let mut slots: Vec<Value> = vec![];
    for (k, v) in pairs {
        let arr = vm.new_array(vec![js(k), js(v)]);
        vm.temp_roots.push(Value::Obj(arr));
        slots.push(Value::Obj(arr));
    }
    if let Kind::Host { slots: sl, .. } = &mut vm.heap.get_mut(o).kind {
        *sl = slots;
    }
    vm.temp_roots.truncate(base);
}

fn usp_append(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let o = usp_this(vm, &t)?;
    let k = rust_string(&vm.to_string(&arg(a, 0))?);
    let v = rust_string(&vm.to_string(&arg(a, 1))?);
    let mut pairs = usp_pairs(vm, o);
    pairs.push((k, v));
    usp_save(vm, o, &pairs);
    Ok(Value::Undefined)
}

fn usp_get(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let o = usp_this(vm, &t)?;
    let k = rust_string(&vm.to_string(&arg(a, 0))?);
    Ok(usp_pairs(vm, o)
        .iter()
        .find(|(n, _)| *n == k)
        .map(|(_, v)| js(v))
        .unwrap_or(Value::Null))
}

fn usp_get_all(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let o = usp_this(vm, &t)?;
    let k = rust_string(&vm.to_string(&arg(a, 0))?);
    let items: Vec<Value> = usp_pairs(vm, o)
        .iter()
        .filter(|(n, _)| *n == k)
        .map(|(_, v)| js(v))
        .collect();
    Ok(Value::Obj(vm.new_array(items)))
}

fn usp_has(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let o = usp_this(vm, &t)?;
    let k = rust_string(&vm.to_string(&arg(a, 0))?);
    Ok(Value::Bool(usp_pairs(vm, o).iter().any(|(n, _)| *n == k)))
}

fn usp_set(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let o = usp_this(vm, &t)?;
    let k = rust_string(&vm.to_string(&arg(a, 0))?);
    let v = rust_string(&vm.to_string(&arg(a, 1))?);
    let mut pairs = usp_pairs(vm, o);
    if let Some(pos) = pairs.iter().position(|(n, _)| *n == k) {
        pairs[pos].1 = v;
        let mut i = pairs.len();
        while i > pos + 1 {
            i -= 1;
            if pairs[i].0 == k {
                pairs.remove(i);
            }
        }
    } else {
        pairs.push((k, v));
    }
    usp_save(vm, o, &pairs);
    Ok(Value::Undefined)
}

fn usp_delete(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let o = usp_this(vm, &t)?;
    let k = rust_string(&vm.to_string(&arg(a, 0))?);
    let mut pairs = usp_pairs(vm, o);
    pairs.retain(|(n, _)| *n != k);
    usp_save(vm, o, &pairs);
    Ok(Value::Undefined)
}

fn usp_tostring(vm: &mut Vm, t: Value, _a: &[Value]) -> Result<Value, Abrupt> {
    let o = usp_this(vm, &t)?;
    let parts: Vec<String> = usp_pairs(vm, o)
        .iter()
        .map(|(k, v)| format!("{}={}", usp_encode(k), usp_encode(v)))
        .collect();
    Ok(js(&parts.join("&")))
}

fn usp_foreach(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let o = usp_this(vm, &t)?;
    let cb = arg(a, 0);
    let this_arg = arg(a, 1);
    let pairs = usp_pairs(vm, o);
    let base = vm.temp_roots.len();
    vm.temp_roots.push(cb.clone());
    for (k, v) in &pairs {
        let _ = vm.call(&cb, this_arg.clone(), &[js(v), js(k), t.clone()]);
    }
    vm.temp_roots.truncate(base);
    Ok(Value::Undefined)
}

fn usp_iter_pairs(vm: &mut Vm, t: &Value, keys: bool) -> Result<Value, Abrupt> {
    let o = usp_this(vm, t)?;
    let pairs = usp_pairs(vm, o);
    let items: Vec<Value> = pairs
        .iter()
        .map(|(k, v)| {
            if keys {
                js(k)
            } else {
                let arr = vm.new_array(vec![js(k), js(v)]);
                Value::Obj(arr)
            }
        })
        .collect();
    Ok(Value::Obj(vm.new_array(items)))
}

fn usp_keys(vm: &mut Vm, t: Value, _a: &[Value]) -> Result<Value, Abrupt> {
    usp_iter_pairs(vm, &t, true)
}
fn usp_values(vm: &mut Vm, t: Value, _a: &[Value]) -> Result<Value, Abrupt> {
    let o = usp_this(vm, &t)?;
    let items: Vec<Value> = usp_pairs(vm, o).iter().map(|(_, v)| js(v)).collect();
    Ok(Value::Obj(vm.new_array(items)))
}
fn usp_entries(vm: &mut Vm, t: Value, _a: &[Value]) -> Result<Value, Abrupt> {
    usp_iter_pairs(vm, &t, false)
}
