//! Web Storage (`localStorage`, `sessionStorage`; HTML 12.2, subset).
//! localStorage is persisted by the embedder per document origin (write-through on every
//! change); sessionStorage lives with the page (deviation: it does not survive navigation
//! within the tab). Methods: getItem, setItem, removeItem, clear, key, length.
//! Not supported: named property access (`localStorage.foo`), the `storage` event.
use super::*;

const TAG_STORAGE: u32 = 8;
const QUOTA: usize = 5 * 1024 * 1024;

fn which(vm: &Vm, t: &Value) -> Option<bool> {
    match t {
        Value::Obj(o) => match &vm.heap.get(*o).kind {
            Kind::Host {
                tag: TAG_STORAGE,
                data,
                ..
            } => Some(*data == 0),
            _ => None,
        },
        _ => None,
    }
}

/// Run `f` on the selected area (true = local). Loads localStorage on first use.
fn with_area<R>(
    vm: &mut Vm,
    t: &Value,
    f: impl FnOnce(&mut Vm, &mut DomHost, bool) -> Result<R, Abrupt>,
) -> Result<R, Abrupt> {
    let Some(local) = which(vm, t) else {
        return Err(type_error(vm, "Illegal invocation"));
    };
    with_host(vm, |vm, h| {
        if local && h.local.is_none() {
            match h.loader.local_storage() {
                Some(items) => h.local = Some(items),
                None => {
                    return Err(dom_exception(
                        vm,
                        h,
                        "SecurityError",
                        "localStorage is not available for this document",
                    ))
                }
            }
        }
        f(vm, h, local)
    })
}

fn items(h: &mut DomHost, local: bool) -> &mut Vec<(String, String)> {
    if local {
        h.local.as_mut().unwrap()
    } else {
        &mut h.session
    }
}

fn str_of(vm: &mut Vm, v: &Value) -> Result<String, Abrupt> {
    let s = vm.to_string(v)?;
    Ok(rust_string(&s))
}

/// `document.cookie` (HTML 3.1.x): brokered to the browser's cookie jar.
pub(crate) fn install_cookie(vm: &mut Vm, document: ObjRef) {
    accessor(
        vm,
        document,
        "cookie",
        |vm, _, _| with_host(vm, |_, h| Ok(js(&h.loader.document_cookie()))),
        |vm, _, a| {
            let v = vm.to_string(&arg(a, 0))?;
            let v = rust_string(&v);
            with_host(vm, |_, h| {
                h.loader.set_document_cookie(&v);
                Ok(Value::Undefined)
            })
        },
    );
}

pub(crate) fn install_storage(vm: &mut Vm) {
    let op = vm.intr.object_proto;
    let proto = vm.alloc(Some(op), Kind::Ordinary);
    vm.host_roots.push(proto);
    interface(vm, "Storage", proto, illegal_ctor);
    for (name, data) in [("localStorage", 0u64), ("sessionStorage", 1u64)] {
        let o = vm.alloc(
            Some(proto),
            Kind::Host {
                tag: TAG_STORAGE,
                data,
                slots: vec![],
            },
        );
        vm.host_roots.push(o);
        let g = vm.global;
        vm.heap
            .get_mut(g)
            .props
            .set(key(name), Value::Obj(o), DEFAULT_FLAGS);
    }
    getter(vm, proto, "length", |vm, t, _| {
        with_area(vm, &t, |_, h, l| Ok(Value::Num(items(h, l).len() as f64)))
    });
    vm.define_native(
        proto,
        "key",
        |vm, t, a| {
            let n = vm.to_number(&arg(a, 0))?;
            with_area(vm, &t, |_, h, l| {
                let it = items(h, l);
                Ok(if n >= 0.0 && (n as usize) < it.len() {
                    js(&it[n as usize].0)
                } else {
                    Value::Null
                })
            })
        },
        1,
    );
    vm.define_native(
        proto,
        "getItem",
        |vm, t, a| {
            let k = str_of(vm, &arg(a, 0))?;
            with_area(vm, &t, |_, h, l| {
                Ok(items(h, l)
                    .iter()
                    .find(|(x, _)| *x == k)
                    .map(|(_, v)| js(v))
                    .unwrap_or(Value::Null))
            })
        },
        1,
    );
    vm.define_native(
        proto,
        "setItem",
        |vm, t, a| {
            let k = str_of(vm, &arg(a, 0))?;
            let v = str_of(vm, &arg(a, 1))?;
            with_area(vm, &t, |vm, h, l| {
                let units = |s: &str| s.encode_utf16().count();
                let it = items(h, l);
                let pos = it.iter().position(|(x, _)| *x == k);
                let used: usize = it.iter().map(|(a, b)| units(a) + units(b)).sum();
                let old = pos.map(|p| units(&it[p].0) + units(&it[p].1)).unwrap_or(0);
                if used - old + units(&k) + units(&v) > QUOTA {
                    return Err(dom_exception(
                        vm,
                        h,
                        "QuotaExceededError",
                        "The quota has been exceeded.",
                    ));
                }
                if l && h.loader.local_storage_set(&k, Some(&v)).is_err() {
                    return Err(dom_exception(
                        vm,
                        h,
                        "QuotaExceededError",
                        "The quota has been exceeded.",
                    ));
                }
                let it = items(h, l);
                match pos {
                    Some(p) => it[p].1 = v,
                    None => it.push((k, v)),
                }
                Ok(Value::Undefined)
            })
        },
        2,
    );
    vm.define_native(
        proto,
        "removeItem",
        |vm, t, a| {
            let k = str_of(vm, &arg(a, 0))?;
            with_area(vm, &t, |_, h, l| {
                if l {
                    let _ = h.loader.local_storage_set(&k, None);
                }
                items(h, l).retain(|(x, _)| *x != k);
                Ok(Value::Undefined)
            })
        },
        1,
    );
    vm.define_native(
        proto,
        "clear",
        |vm, t, _| {
            with_area(vm, &t, |_, h, l| {
                if l {
                    h.loader.local_storage_clear();
                }
                items(h, l).clear();
                Ok(Value::Undefined)
            })
        },
        0,
    );
}
