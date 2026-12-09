//! `window.location` / `document.location` / `document.URL` (HTML 7.2.4 subset).
//! Navigation is not performed here: assigning `href`, `assign()`, `replace()` and `reload()`
//! record a navigation request that the embedder (the browser, after policy checks) follows
//! after the current task. `replace()` is treated like `assign()` (no history distinction yet).
use super::*;

fn current(vm: &mut Vm) -> Result<Option<url::Url>, Abrupt> {
    with_host(vm, |_, h| Ok(url::Url::parse(&h.url).ok()))
}

macro_rules! part {
    ($name:ident, $f:expr) => {
        fn $name(vm: &mut Vm, _t: Value, _a: &[Value]) -> Result<Value, Abrupt> {
            let u = current(vm)?;
            let f: fn(&url::Url) -> String = $f;
            Ok(js(&u.as_ref().map(f).unwrap_or_default()))
        }
    };
}

part!(href, |u| u.to_string());
part!(protocol, |u| format!("{}:", u.scheme()));
part!(host, |u| match (u.host_str(), u.port()) {
    (Some(h), Some(p)) => format!("{h}:{p}"),
    (Some(h), None) => h.to_string(),
    _ => String::new(),
});
part!(hostname, |u| u.host_str().unwrap_or("").to_string());
part!(port, |u| u
    .port()
    .map(|p| p.to_string())
    .unwrap_or_default());
part!(pathname, |u| u.path().to_string());
part!(search, |u| u
    .query()
    .filter(|q| !q.is_empty())
    .map(|q| format!("?{q}"))
    .unwrap_or_default());
part!(hash, |u| u
    .fragment()
    .filter(|q| !q.is_empty())
    .map(|q| format!("#{q}"))
    .unwrap_or_default());
part!(origin, |u| u.origin().ascii_serialization());

/// Resolve and record a navigation request.
fn request(vm: &mut Vm, target: &Value) -> Result<Value, Abrupt> {
    let s = vm.to_string(target)?;
    let s = rust_string(&s);
    with_host(vm, |vm, h| {
        let base = url::Url::parse(&h.url).ok();
        let u = match &base {
            Some(b) => b.join(s.trim()),
            None => url::Url::parse(s.trim()),
        };
        let Ok(u) = u else {
            return Err(dom_exception(
                vm,
                h,
                "SyntaxError",
                &format!("'{s}' is not a valid URL"),
            ));
        };
        if u.scheme() == "javascript" {
            if !h.unsupported.iter().any(|x| x == "javascript: URLs") {
                h.unsupported.push("javascript: URLs".into());
            }
            return Ok(Value::Undefined);
        }
        h.navigation = Some(u.to_string());
        h.navigation_body = None;
        Ok(Value::Undefined)
    })
}

fn set_href(vm: &mut Vm, _t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    request(vm, &arg(a, 0))
}

pub(crate) fn install_location(vm: &mut Vm, document_proto: ObjRef) {
    let op = vm.intr.object_proto;
    let loc = vm.alloc(Some(op), Kind::Ordinary);
    vm.host_roots.push(loc);
    accessor(vm, loc, "href", href, set_href);
    for (name, f) in [
        ("protocol", protocol as NativeFn),
        ("host", host),
        ("hostname", hostname),
        ("port", port),
        ("pathname", pathname),
        ("search", search),
        ("hash", hash),
        ("origin", origin),
    ] {
        getter(vm, loc, name, f);
    }
    vm.define_native(loc, "assign", |vm, _, a| request(vm, &arg(a, 0)), 1);
    vm.define_native(loc, "replace", |vm, _, a| request(vm, &arg(a, 0)), 1);
    vm.define_native(
        loc,
        "reload",
        |vm, _, _| {
            with_host(vm, |_, h| {
                h.navigation = Some(h.url.clone());
                h.navigation_body = None;
                Ok(Value::Undefined)
            })
        },
        0,
    );
    vm.define_native(loc, "toString", href, 0);
    let g = vm.global;
    vm.heap
        .get_mut(g)
        .props
        .set(key("location"), Value::Obj(loc), DEFAULT_FLAGS);
    let l = Value::Obj(loc);
    let lg = vm.native(
        "get location",
        |vm, _, _| {
            let g = Value::Obj(vm.global);
            vm.get(&g, &key("location"))
        },
        0,
        false,
    );
    let _ = l;
    vm.define_accessor(
        document_proto,
        key("location"),
        Value::Obj(lg),
        true,
        CONFIGURABLE,
    );
    getter(vm, document_proto, "URL", href);
    getter(vm, document_proto, "documentURI", href);
}
