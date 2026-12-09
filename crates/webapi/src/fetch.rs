//! `fetch()` (Fetch Standard subset), `Response` and `Headers`.
//! The request is performed synchronously by the embedder ([`PageLoader::fetch`], which
//! applies the network policy, same-origin/CORS checks and header filtering); the returned
//! promise settles asynchronously (promise jobs). Supported: GET and HEAD, string/URL input,
//! `Response.status/ok/statusText/url/redirected/type/headers/bodyUsed`, `text()`, `json()`,
//! `Headers.get/has/forEach`. Not supported (explicit rejections): other methods, request
//! bodies, `Request` objects as input, credentials/cookies, `arrayBuffer()`/`blob()`/
//! `formData()`, streaming bodies, AbortSignal.
use super::*;
use aeris_js::builtins_promise::{fulfill_promise, new_promise, reject_promise};

const TAG_RESPONSE: u32 = 6;
const TAG_HEADERS: u32 = 7;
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
    if let Value::Obj(_) = init {
        let m = vm.get(&init, &key("method"))?;
        if !matches!(m, Value::Undefined) {
            let m = vm.to_string(&m)?;
            method = rust_string(&m).to_ascii_uppercase();
        }
        let body = vm.get(&init, &key("body"))?;
        if !matches!(body, Value::Undefined | Value::Null) {
            let e = type_err_value(vm, "fetch: request bodies are not supported");
            return Ok(rejected(vm, e));
        }
    }
    if !matches!(method.as_str(), "GET" | "HEAD") {
        let e = type_err_value(vm, &format!("fetch: method {method} is not supported"));
        return Ok(rejected(vm, e));
    }
    let r = with_host(vm, |_, h| {
        let base = url::Url::parse(&h.url).ok();
        let abs = match &base {
            Some(b) => b.join(url.trim()),
            None => url::Url::parse(url.trim()),
        };
        Ok(match abs {
            Ok(u) if matches!(u.scheme(), "http" | "https" | "data") => {
                h.loader.fetch(u.as_str(), &method)
            }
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
