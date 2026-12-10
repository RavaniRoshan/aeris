//! Standard library subset. Anything not listed here is absent (calling it raises TypeError
//! "... is not a function"); nothing returns fake success.
//!
//! GC rule for natives: any object held in a Rust local across `vm.call` must be in
//! `vm.temp_roots` for the duration of the call.
use crate::builtins_array::rooted;
use crate::value::number_to_string;
use crate::vm::*;
use crate::JsStr;

fn arg(a: &[Value], i: usize) -> Value {
    a.get(i).cloned().unwrap_or(Value::Undefined)
}

fn str_of(v: &Value) -> Option<&Key> {
    match v {
        Value::Str(s) => Some(s),
        _ => None,
    }
}

fn set_hidden(vm: &mut Vm, o: ObjRef, k: &str, v: Value) {
    vm.heap.get_mut(o).props.set(key(k), v, HIDDEN);
}
fn set_const(vm: &mut Vm, o: ObjRef, k: &str, v: Value) {
    vm.heap.get_mut(o).props.set(key(k), v, 0);
}

fn ctor(vm: &mut Vm, name: &'static str, f: NativeFn, arity: u32, proto: ObjRef) -> ObjRef {
    let c = vm.native(name, f, arity, true);
    vm.heap
        .get_mut(c)
        .props
        .set(key("prototype"), Value::Obj(proto), 0);
    set_hidden(vm, proto, "constructor", Value::Obj(c));
    let g = vm.global;
    set_hidden(vm, g, name, Value::Obj(c));
    c
}

pub fn install(vm: &mut Vm) {
    let g = vm.global;
    let i = &vm.intr;
    let (op, fp, ap, sp, np, bp, ep) = (
        i.object_proto,
        i.function_proto,
        i.array_proto,
        i.string_proto,
        i.number_proto,
        i.boolean_proto,
        i.error_proto,
    );
    set_hidden(vm, g, "globalThis", Value::Obj(g));
    set_const(vm, g, "undefined", Value::Undefined);
    set_const(vm, g, "NaN", Value::Num(f64::NAN));
    set_const(vm, g, "Infinity", Value::Num(f64::INFINITY));

    // Object
    let oc = ctor(vm, "Object", object_ctor, 1, op);
    vm.define_native(oc, "keys", |vm, _, a| list_from_keys(vm, &arg(a, 0), 0), 1);
    vm.define_native(
        oc,
        "values",
        |vm, _, a| list_from_keys(vm, &arg(a, 0), 1),
        1,
    );
    vm.define_native(
        oc,
        "entries",
        |vm, _, a| list_from_keys(vm, &arg(a, 0), 2),
        1,
    );
    vm.define_native(oc, "assign", object_assign, 2);
    vm.define_native(
        oc,
        "create",
        |vm, _, a| match arg(a, 0) {
            Value::Obj(p) if a.len() < 2 => Ok(Value::Obj(vm.alloc(Some(p), Kind::Ordinary))),
            Value::Null if a.len() < 2 => Ok(Value::Obj(vm.alloc(None, Kind::Ordinary))),
            _ if a.len() >= 2 => throw!(
                vm,
                TypeError,
                "unsupported: Object.create with property descriptors"
            ),
            _ => throw!(
                vm,
                TypeError,
                "Object prototype may only be an Object or null"
            ),
        },
        2,
    );
    vm.define_native(
        oc,
        "getPrototypeOf",
        |vm, _, a| {
            let o = vm.to_object(&arg(a, 0))?;
            Ok(vm
                .x_get_prototype_of(o)?
                .map(Value::Obj)
                .unwrap_or(Value::Null))
        },
        1,
    );
    vm.define_native(
        oc,
        "setPrototypeOf",
        |vm, _, a| {
            let o = arg(a, 0);
            if matches!(o, Value::Undefined | Value::Null) {
                throw!(
                    vm,
                    TypeError,
                    "Object.setPrototypeOf called on null or undefined"
                );
            }
            let p = match arg(a, 1) {
                Value::Obj(p) => Some(p),
                Value::Null => None,
                _ => throw!(
                    vm,
                    TypeError,
                    "Object prototype may only be an Object or null"
                ),
            };
            let Value::Obj(ob) = o else { return Ok(o) };
            if !vm.x_set_prototype_of(ob, p)? {
                throw!(
                    vm,
                    TypeError,
                    "Cyclic __proto__ value, non-extensible object or immutable prototype"
                );
            }
            Ok(o)
        },
        2,
    );
    vm.define_native(oc, "defineProperty", object_define_property, 3);
    vm.define_native(
        oc,
        "getOwnPropertyDescriptor",
        object_get_own_property_descriptor,
        2,
    );
    vm.define_native(
        op,
        "hasOwnProperty",
        |vm, t, a| {
            let k = vm.to_key(&arg(a, 0))?;
            let o = vm.to_object(&t)?;
            Ok(Value::Bool(vm.x_get_own_property(o, &k)?.is_some()))
        },
        1,
    );
    vm.define_native(
        op,
        "isPrototypeOf",
        |vm, t, a| {
            let (Value::Obj(p), Value::Obj(v)) = (t, arg(a, 0)) else {
                return Ok(Value::Bool(false));
            };
            let mut cur = vm.x_get_prototype_of(v)?;
            while let Some(c) = cur {
                if c == p {
                    return Ok(Value::Bool(true));
                }
                cur = vm.x_get_prototype_of(c)?;
            }
            Ok(Value::Bool(false))
        },
        1,
    );
    vm.define_native(op, "toString", object_to_string, 0);
    vm.define_native(op, "valueOf", |_, t, _| Ok(t), 0);

    // Function
    let fc = vm.native(
        "Function",
        |vm, _, _| {
            throw!(
                vm,
                TypeError,
                "unsupported: Function constructor (dynamic code)"
            )
        },
        1,
        true,
    );
    vm.heap
        .get_mut(fc)
        .props
        .set(key("prototype"), Value::Obj(fp), 0);
    set_hidden(vm, fp, "constructor", Value::Obj(fc));
    set_hidden(vm, g, "Function", Value::Obj(fc));
    vm.define_native(
        fp,
        "call",
        |vm, t, a| {
            let rest = if a.len() > 1 { &a[1..] } else { &[] };
            vm.call(&t, arg(a, 0), rest)
        },
        1,
    );
    vm.define_native(
        fp,
        "apply",
        |vm, t, a| {
            if !vm.is_callable(&t) {
                throw!(
                    vm,
                    TypeError,
                    "Function.prototype.apply was called on a non-function"
                );
            }
            let args = match arg(a, 1) {
                Value::Undefined | Value::Null => vec![],
                v => crate::builtins_core::list_from_array_like(vm, &v)?,
            };
            let base = vm.temp_roots.len();
            vm.temp_roots.extend(args.iter().cloned());
            let r = vm.call(&t, arg(a, 0), &args);
            vm.temp_roots.truncate(base);
            r
        },
        2,
    );
    vm.define_native(
        fp,
        "bind",
        |vm, t, a| {
            let Value::Obj(target) = t else {
                throw!(vm, TypeError, "Bind must be called on a function")
            };
            if !vm.is_callable(&t) {
                throw!(vm, TypeError, "Bind must be called on a function");
            }
            let fp = vm.intr.function_proto;
            let b = vm.alloc(
                Some(fp),
                Kind::Bound {
                    target,
                    this: arg(a, 0),
                    args: a.iter().skip(1).cloned().collect(),
                },
            );
            Ok(Value::Obj(b))
        },
        1,
    );
    vm.define_native(
        fp,
        "toString",
        |vm, t, _| {
            let n = vm.get(&t, &key("name"))?;
            let n = vm.to_string(&n)?;
            Ok(js(&format!(
                "function {}() {{ [native code] }}",
                rust_string(&n)
            )))
        },
        0,
    );

    // Errors
    let ec = ctor(vm, "Error", |vm, t, a| make_error(vm, t, a, "Error"), 1, ep);
    let _ = ec;
    set_hidden(vm, ep, "name", js("Error"));
    set_hidden(vm, ep, "message", js(""));
    vm.define_native(
        ep,
        "toString",
        |vm, t, _| {
            let n = vm.get(&t, &key("name"))?;
            let m = vm.get(&t, &key("message"))?;
            let n = if matches!(n, Value::Undefined) {
                jstr("Error")
            } else {
                vm.to_string(&n)?
            };
            let m = if matches!(m, Value::Undefined) {
                jstr("")
            } else {
                vm.to_string(&m)?
            };
            Ok(match (n.is_empty(), m.is_empty()) {
                (_, true) => Value::Str(n),
                (true, _) => Value::Str(m),
                _ => js(&format!("{}: {}", rust_string(&n), rust_string(&m))),
            })
        },
        0,
    );
    let subs: [(&'static str, ObjRef, NativeFn); 4] = [
        ("TypeError", vm.intr.type_error_proto, |vm, t, a| {
            make_error(vm, t, a, "TypeError")
        }),
        ("RangeError", vm.intr.range_error_proto, |vm, t, a| {
            make_error(vm, t, a, "RangeError")
        }),
        (
            "ReferenceError",
            vm.intr.reference_error_proto,
            |vm, t, a| make_error(vm, t, a, "ReferenceError"),
        ),
        ("SyntaxError", vm.intr.syntax_error_proto, |vm, t, a| {
            make_error(vm, t, a, "SyntaxError")
        }),
    ];
    for (name, proto, f) in subs {
        ctor(vm, name, f, 1, proto);
        set_hidden(vm, proto, "name", js(name));
        set_hidden(vm, proto, "message", js(""));
    }

    // Array
    ctor(vm, "Array", array_ctor, 1, ap);

    // String
    let sc = ctor(
        vm,
        "String",
        |vm, _, a| {
            if vm.constructing {
                throw!(vm, TypeError, "unsupported: String wrapper objects");
            }
            if a.is_empty() {
                return Ok(js(""));
            }
            Ok(Value::Str(vm.to_string(&a[0])?))
        },
        1,
        sp,
    );
    vm.define_native(
        sc,
        "fromCharCode",
        |vm, _, a| {
            let mut s = vec![];
            for v in a {
                s.push(to_uint32(vm.to_number(v)?) as u16);
            }
            vm.make_str(s)
        },
        1,
    );
    install_string_proto(vm, sp);

    // Number / Boolean
    let nc = ctor(
        vm,
        "Number",
        |vm, _, a| {
            if vm.constructing {
                throw!(vm, TypeError, "unsupported: Number wrapper objects");
            }
            Ok(Value::Num(if a.is_empty() {
                0.0
            } else {
                vm.to_number(&a[0])?
            }))
        },
        1,
        np,
    );
    set_const(vm, nc, "MAX_SAFE_INTEGER", Value::Num(9007199254740991.0));
    set_const(vm, nc, "MIN_SAFE_INTEGER", Value::Num(-9007199254740991.0));
    set_const(vm, nc, "EPSILON", Value::Num(f64::EPSILON));
    set_const(vm, nc, "MAX_VALUE", Value::Num(f64::MAX));
    set_const(vm, nc, "MIN_VALUE", Value::Num(5e-324));
    set_const(vm, nc, "NaN", Value::Num(f64::NAN));
    set_const(vm, nc, "POSITIVE_INFINITY", Value::Num(f64::INFINITY));
    set_const(vm, nc, "NEGATIVE_INFINITY", Value::Num(f64::NEG_INFINITY));
    vm.define_native(
        nc,
        "isInteger",
        |_, _, a| {
            Ok(Value::Bool(
                matches!(arg(a, 0), Value::Num(n) if n.is_finite() && n.fract() == 0.0),
            ))
        },
        1,
    );
    vm.define_native(nc, "isSafeInteger", |_, _, a| Ok(Value::Bool(matches!(arg(a, 0), Value::Num(n) if n.is_finite() && n.fract() == 0.0 && n.abs() <= 9007199254740991.0))), 1);
    vm.define_native(
        nc,
        "isFinite",
        |_, _, a| {
            Ok(Value::Bool(
                matches!(arg(a, 0), Value::Num(n) if n.is_finite()),
            ))
        },
        1,
    );
    vm.define_native(
        nc,
        "isNaN",
        |_, _, a| {
            Ok(Value::Bool(
                matches!(arg(a, 0), Value::Num(n) if n.is_nan()),
            ))
        },
        1,
    );
    vm.define_native(np, "toString", number_to_string_method, 1);
    vm.define_native(np, "toFixed", number_to_fixed, 1);
    vm.define_native(
        np,
        "valueOf",
        |vm, t, _| match t {
            Value::Num(_) => Ok(t),
            _ => throw!(
                vm,
                TypeError,
                "Number.prototype.valueOf requires that 'this' be a Number"
            ),
        },
        0,
    );
    ctor(
        vm,
        "Boolean",
        |vm, _, a| {
            if vm.constructing {
                throw!(vm, TypeError, "unsupported: Boolean wrapper objects");
            }
            Ok(Value::Bool(vm.truthy(&arg(a, 0))))
        },
        1,
        bp,
    );
    vm.define_native(
        bp,
        "toString",
        |vm, t, _| match t {
            Value::Bool(b) => Ok(js(if b { "true" } else { "false" })),
            _ => throw!(
                vm,
                TypeError,
                "Boolean.prototype.toString requires that 'this' be a Boolean"
            ),
        },
        0,
    );
    vm.define_native(
        bp,
        "valueOf",
        |vm, t, _| match t {
            Value::Bool(_) => Ok(t),
            _ => throw!(
                vm,
                TypeError,
                "Boolean.prototype.valueOf requires that 'this' be a Boolean"
            ),
        },
        0,
    );

    // Globals
    let pi = vm.define_native(g, "parseInt", parse_int, 2);
    let pf = vm.define_native(g, "parseFloat", parse_float, 1);
    set_hidden(vm, nc, "parseInt", Value::Obj(pi));
    set_hidden(vm, nc, "parseFloat", Value::Obj(pf));
    vm.define_native(
        g,
        "isNaN",
        |vm, _, a| Ok(Value::Bool(vm.to_number(&arg(a, 0))?.is_nan())),
        1,
    );
    vm.define_native(
        g,
        "isFinite",
        |vm, _, a| Ok(Value::Bool(vm.to_number(&arg(a, 0))?.is_finite())),
        1,
    );
    vm.define_native(
        g,
        "gcStats",
        |vm, _, _| {
            vm.collect_garbage();
            let o = vm.new_object();
            let (c, live, peak) = vm.stats();
            vm.heap
                .get_mut(o)
                .props
                .set(key("collections"), Value::Num(c as f64), DEFAULT_FLAGS);
            vm.heap
                .get_mut(o)
                .props
                .set(key("live"), Value::Num(live as f64), DEFAULT_FLAGS);
            vm.heap
                .get_mut(o)
                .props
                .set(key("peak"), Value::Num(peak as f64), DEFAULT_FLAGS);
            Ok(Value::Obj(o))
        },
        0,
    );

    install_math(vm);
    install_json(vm);

    let console = vm.new_object();
    set_hidden(vm, g, "console", Value::Obj(console));
    for name in ["log", "info", "warn", "error", "debug"] {
        vm.define_native(console, name, console_log, 0);
    }
}

// ---------- Object ----------

fn object_ctor(vm: &mut Vm, _t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    match arg(a, 0) {
        Value::Undefined | Value::Null => Ok(Value::Obj(vm.new_object())),
        Value::Obj(o) => Ok(Value::Obj(o)),
        v => Ok(Value::Obj(vm.to_object(&v)?)),
    }
}

fn list_from_keys(vm: &mut Vm, v: &Value, mode: u8) -> Result<Value, Abrupt> {
    let o = vm.to_object(v)?;
    // EnumerableOwnProperties (7.3.23): the enumerability check is interleaved with [[Get]].
    let base = vm.temp_roots.len();
    vm.temp_roots.push(Value::Obj(o));
    let r = (|| {
        let keys = vm.x_own_property_keys(o)?;
        let mut out = vec![];
        for k in keys {
            let PKey::S(ks) = &k else { continue };
            let ks = ks.clone();
            if !vm
                .x_get_own_property(o, &k)?
                .is_some_and(|d| d.enumerable == Some(true))
            {
                continue;
            }
            let item = match mode {
                0 => Value::Str(ks),
                1 => vm.get(&Value::Obj(o), &k)?,
                _ => {
                    let val = vm.get(&Value::Obj(o), &k)?;
                    Value::Obj(vm.new_array(vec![Value::Str(ks), val]))
                }
            };
            vm.temp_roots.push(item.clone());
            out.push(item);
        }
        Ok(Value::Obj(vm.new_array(out)))
    })();
    vm.temp_roots.truncate(base);
    r
}

/// Object.defineProperty (ECMA-262 20.1.2.4).
fn object_define_property(vm: &mut Vm, _t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let Value::Obj(o) = arg(a, 0) else {
        throw!(vm, TypeError, "Object.defineProperty called on non-object")
    };
    let k = vm.to_key(&arg(a, 1))?;
    let d = vm.to_property_descriptor(&arg(a, 2))?;
    let disp = k.display();
    if !vm.define_own_property(o, k, d)? {
        throw!(vm, TypeError, "Cannot redefine property: {disp}");
    }
    Ok(Value::Obj(o))
}

/// Object.getOwnPropertyDescriptor (20.1.2.8).
fn object_get_own_property_descriptor(
    vm: &mut Vm,
    _t: Value,
    a: &[Value],
) -> Result<Value, Abrupt> {
    let o = vm.to_object(&arg(a, 0))?;
    let k = vm.to_key(&arg(a, 1))?;
    match vm.x_get_own_property(o, &k)? {
        Some(d) => Ok(vm.from_property_descriptor(&d)),
        None => Ok(Value::Undefined),
    }
}

fn object_assign(vm: &mut Vm, _t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let target = vm.to_object(&arg(a, 0))?;
    for src in a.iter().skip(1) {
        if matches!(src, Value::Undefined | Value::Null) {
            continue;
        }
        let s = vm.to_object(src)?;
        let sv = Value::Obj(s);
        rooted(vm, &[sv.clone(), Value::Obj(target)], |vm| {
            for k in vm.x_own_property_keys(s)? {
                if vm
                    .x_get_own_property(s, &k)?
                    .is_some_and(|d| d.enumerable == Some(true))
                {
                    let v = vm.get(&sv, &k)?;
                    vm.set_strict(&Value::Obj(target), k, v)?;
                }
            }
            Ok(())
        })?;
    }
    Ok(Value::Obj(target))
}

/// Object.prototype.toString (20.1.3.6), including @@toStringTag.
fn object_to_string(vm: &mut Vm, t: Value, _a: &[Value]) -> Result<Value, Abrupt> {
    let o = match &t {
        Value::Undefined | Value::Empty => return Ok(js("[object Undefined]")),
        Value::Null => return Ok(js("[object Null]")),
        v => vm.to_object(v)?,
    };
    let is_arr = vm.x_is_array(&Value::Obj(o))?;
    let builtin = match &vm.heap.get(o).kind {
        _ if is_arr => "Array",
        Kind::Proxy { call: true, .. } => "Function",
        Kind::Arguments { .. } => "Arguments",
        Kind::Date(_) => "Date",
        Kind::Closure(_)
        | Kind::Native { .. }
        | Kind::NativeClosure { .. }
        | Kind::Bound { .. } => "Function",
        Kind::Error => "Error",
        Kind::Primitive(Value::Bool(_)) => "Boolean",
        Kind::Primitive(Value::Num(_)) => "Number",
        Kind::Primitive(Value::Str(_)) => "String",
        _ => "Object",
    };
    let tag = vm.get(&Value::Obj(o), &PKey::Y(vm.wks.to_string_tag.clone()))?;
    let tag = match tag {
        Value::Str(s) => rust_string(&s),
        _ => builtin.to_string(),
    };
    Ok(js(&format!("[object {tag}]")))
}

fn make_error(vm: &mut Vm, t: Value, a: &[Value], kind: &str) -> Result<Value, Abrupt> {
    let o = match (vm.constructing, &t) {
        (true, Value::Obj(o)) => *o,
        _ => {
            let Abrupt::Throw(Value::Obj(o)) = vm.error(kind, String::new()) else {
                unreachable!()
            };
            vm.heap.get_mut(o).props.remove(&key("message"));
            o
        }
    };
    vm.heap.get_mut(o).kind = Kind::Error;
    let m = arg(a, 0);
    if !matches!(m, Value::Undefined) {
        let s = vm.to_string(&m)?;
        vm.heap
            .get_mut(o)
            .props
            .set(key("message"), Value::Str(s), HIDDEN);
    }
    Ok(Value::Obj(o))
}

// ---------- Array ----------

fn array_ctor(vm: &mut Vm, _t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    if let [Value::Num(n)] = a {
        if *n < 0.0 || n.fract() != 0.0 || *n > u32::MAX as f64 {
            throw!(vm, RangeError, "Invalid array length");
        }
        if *n as usize > 1 << 24 {
            throw!(
                vm,
                RangeError,
                "unsupported: array length exceeds dense array limit"
            );
        }
        return Ok(Value::Obj(vm.new_array(vec![Value::Empty; *n as usize])));
    }
    Ok(Value::Obj(vm.new_array(a.to_vec())))
}

fn items(vm: &mut Vm, o: ObjRef) -> &mut Vec<Value> {
    match &mut vm.heap.get_mut(o).kind {
        Kind::Array(v) => v,
        _ => unreachable!(),
    }
}

fn len(vm: &Vm, o: ObjRef) -> usize {
    match &vm.heap.get(o).kind {
        Kind::Array(v) => v.len(),
        _ => 0,
    }
}

fn elem(vm: &Vm, o: ObjRef, i: usize) -> Value {
    match &vm.heap.get(o).kind {
        Kind::Array(v) => match v.get(i) {
            Some(Value::Empty) | None => Value::Undefined,
            Some(x) => x.clone(),
        },
        _ => Value::Undefined,
    }
}

fn has_elem(vm: &Vm, o: ObjRef, i: usize) -> bool {
    matches!(&vm.heap.get(o).kind, Kind::Array(v) if v.get(i).is_some_and(|x| !matches!(x, Value::Empty)))
}

fn rel_index(vm: &mut Vm, v: &Value, len: usize, default: usize) -> Result<usize, Abrupt> {
    if matches!(v, Value::Undefined) {
        return Ok(default);
    }
    let n = vm.to_number(v)?;
    let n = if n.is_nan() { 0.0 } else { n.trunc() };
    Ok(if n < 0.0 {
        (len as f64 + n).max(0.0) as usize
    } else {
        (n as usize).min(len)
    })
}

// ---------- String ----------

fn this_str(vm: &mut Vm, t: &Value) -> Result<Key, Abrupt> {
    match t {
        Value::Undefined | Value::Null => throw!(
            vm,
            TypeError,
            "String.prototype method called on null or undefined"
        ),
        v => vm.to_string(v),
    }
}

fn find_sub(h: &[u16], n: &[u16], from: usize) -> Option<usize> {
    if n.is_empty() {
        return Some(from.min(h.len()));
    }
    if n.len() > h.len() {
        return None;
    }
    (from..=h.len() - n.len()).find(|i| &h[*i..*i + n.len()] == n)
}

fn map_chars(s: &[u16], upper: bool) -> JsStr {
    let mut out = vec![];
    for r in char::decode_utf16(s.iter().copied()) {
        match r {
            Ok(c) => {
                let mut b = [0u16; 2];
                if upper {
                    for u in c.to_uppercase() {
                        out.extend_from_slice(u.encode_utf16(&mut b));
                    }
                } else {
                    for u in c.to_lowercase() {
                        out.extend_from_slice(u.encode_utf16(&mut b));
                    }
                }
            }
            Err(e) => out.push(e.unpaired_surrogate()),
        }
    }
    out
}

fn install_string_proto(vm: &mut Vm, sp: ObjRef) {
    vm.define_native(
        sp,
        "toString",
        |vm, t, _| match t {
            Value::Str(_) => Ok(t),
            _ => throw!(
                vm,
                TypeError,
                "String.prototype.toString requires that 'this' be a String"
            ),
        },
        0,
    );
    vm.define_native(
        sp,
        "valueOf",
        |vm, t, _| match t {
            Value::Str(_) => Ok(t),
            _ => throw!(
                vm,
                TypeError,
                "String.prototype.valueOf requires that 'this' be a String"
            ),
        },
        0,
    );
    vm.define_native(
        sp,
        "charAt",
        |vm, t, a| {
            let s = this_str(vm, &t)?;
            let i = vm.to_number(&arg(a, 0))?;
            let i = if i.is_nan() { 0.0 } else { i.trunc() };
            Ok(if i >= 0.0 && (i as usize) < s.len() {
                Value::Str(vec![s[i as usize]].into())
            } else {
                js("")
            })
        },
        1,
    );
    vm.define_native(
        sp,
        "charCodeAt",
        |vm, t, a| {
            let s = this_str(vm, &t)?;
            let i = vm.to_number(&arg(a, 0))?;
            let i = if i.is_nan() { 0.0 } else { i.trunc() };
            Ok(Value::Num(if i >= 0.0 && (i as usize) < s.len() {
                s[i as usize] as f64
            } else {
                f64::NAN
            }))
        },
        1,
    );
    vm.define_native(
        sp,
        "codePointAt",
        |vm, t, a| {
            let s = this_str(vm, &t)?;
            let i = vm.to_number(&arg(a, 0))?;
            let i = if i.is_nan() { 0 } else { i.trunc() as i64 };
            if i < 0 || i as usize >= s.len() {
                return Ok(Value::Undefined);
            }
            let i = i as usize;
            let c = s[i] as u32;
            if (0xD800..0xDC00).contains(&c)
                && i + 1 < s.len()
                && (0xDC00..0xE000).contains(&(s[i + 1] as u32))
            {
                return Ok(Value::Num(
                    (((c - 0xD800) << 10) + (s[i + 1] as u32 - 0xDC00) + 0x10000) as f64,
                ));
            }
            Ok(Value::Num(c as f64))
        },
        1,
    );
    vm.define_native(
        sp,
        "indexOf",
        |vm, t, a| {
            let s = this_str(vm, &t)?;
            let n = vm.to_string(&arg(a, 0))?;
            let from = vm.to_number(&arg(a, 1))?;
            let from = if from.is_nan() {
                0
            } else {
                from.max(0.0) as usize
            };
            Ok(Value::Num(
                find_sub(&s, &n, from.min(s.len()))
                    .map(|i| i as f64)
                    .unwrap_or(-1.0),
            ))
        },
        1,
    );
    vm.define_native(
        sp,
        "lastIndexOf",
        |vm, t, a| {
            let s = this_str(vm, &t)?;
            let n = vm.to_string(&arg(a, 0))?;
            if n.len() > s.len() {
                return Ok(Value::Num(-1.0));
            }
            Ok(Value::Num(
                (0..=s.len() - n.len())
                    .rev()
                    .find(|i| s[*i..*i + n.len()] == n[..])
                    .map(|i| i as f64)
                    .unwrap_or(-1.0),
            ))
        },
        1,
    );
    vm.define_native(
        sp,
        "includes",
        |vm, t, a| {
            let s = this_str(vm, &t)?;
            let n = vm.to_string(&arg(a, 0))?;
            Ok(Value::Bool(find_sub(&s, &n, 0).is_some()))
        },
        1,
    );
    vm.define_native(
        sp,
        "startsWith",
        |vm, t, a| {
            let s = this_str(vm, &t)?;
            let n = vm.to_string(&arg(a, 0))?;
            Ok(Value::Bool(s.starts_with(&n)))
        },
        1,
    );
    vm.define_native(
        sp,
        "endsWith",
        |vm, t, a| {
            let s = this_str(vm, &t)?;
            let n = vm.to_string(&arg(a, 0))?;
            Ok(Value::Bool(s.ends_with(&n)))
        },
        1,
    );
    vm.define_native(
        sp,
        "slice",
        |vm, t, a| {
            let s = this_str(vm, &t)?;
            let st = rel_index(vm, &arg(a, 0), s.len(), 0)?;
            let e = rel_index(vm, &arg(a, 1), s.len(), s.len())?;
            Ok(Value::Str(
                if st < e { s[st..e].to_vec() } else { vec![] }.into(),
            ))
        },
        2,
    );
    vm.define_native(
        sp,
        "substring",
        |vm, t, a| {
            let s = this_str(vm, &t)?;
            let clamp = |vm: &mut Vm, v: &Value, d: usize| -> Result<usize, Abrupt> {
                if matches!(v, Value::Undefined) {
                    return Ok(d);
                }
                let n = vm.to_number(v)?;
                Ok(if n.is_nan() {
                    0
                } else {
                    n.clamp(0.0, s.len() as f64) as usize
                })
            };
            let x = clamp(vm, &arg(a, 0), 0)?;
            let y = clamp(vm, &arg(a, 1), s.len())?;
            let (x, y) = (x.min(y), x.max(y));
            Ok(Value::Str(s[x..y].to_vec().into()))
        },
        2,
    );
    vm.define_native(
        sp,
        "toUpperCase",
        |vm, t, _| {
            let s = this_str(vm, &t)?;
            vm.make_str(map_chars(&s, true))
        },
        0,
    );
    vm.define_native(
        sp,
        "toLowerCase",
        |vm, t, _| {
            let s = this_str(vm, &t)?;
            vm.make_str(map_chars(&s, false))
        },
        0,
    );
    vm.define_native(
        sp,
        "trim",
        |vm, t, _| {
            let s = this_str(vm, &t)?;
            Ok(Value::Str(trim_js(&s).to_vec().into()))
        },
        0,
    );
    vm.define_native(
        sp,
        "trimStart",
        |vm, t, _| {
            let s = this_str(vm, &t)?;
            let tr = trim_js(&s);
            let start = if tr.is_empty() {
                s.len()
            } else {
                s.len() - tr.len() - (s.len() - (s.iter().rposition(|_| true).unwrap_or(0) + 1))
            };
            let _ = start;
            let a = s
                .iter()
                .position(|c| !trim_js(&[*c]).is_empty())
                .unwrap_or(s.len());
            Ok(Value::Str(s[a..].to_vec().into()))
        },
        0,
    );
    vm.define_native(
        sp,
        "trimEnd",
        |vm, t, _| {
            let s = this_str(vm, &t)?;
            let b = s
                .iter()
                .rposition(|c| !trim_js(&[*c]).is_empty())
                .map(|i| i + 1)
                .unwrap_or(0);
            Ok(Value::Str(s[..b].to_vec().into()))
        },
        0,
    );
    vm.define_native(
        sp,
        "split",
        |vm, t, a| {
            let s = this_str(vm, &t)?;
            let limit = match arg(a, 1) {
                Value::Undefined => u32::MAX as usize,
                v => to_uint32(vm.to_number(&v)?) as usize,
            };
            let sep = arg(a, 0);
            let mut out: Vec<Value> = vec![];
            if matches!(sep, Value::Undefined) {
                out.push(Value::Str(s.clone()));
            } else {
                let sep = vm.to_string(&sep)?;
                if sep.is_empty() {
                    out.extend(s.iter().map(|u| Value::Str(vec![*u].into())));
                } else {
                    let mut start = 0;
                    while let Some(i) = find_sub(&s, &sep, start) {
                        out.push(Value::Str(s[start..i].to_vec().into()));
                        start = i + sep.len();
                    }
                    out.push(Value::Str(s[start..].to_vec().into()));
                }
            }
            out.truncate(limit);
            Ok(Value::Obj(vm.new_array(out)))
        },
        2,
    );
    vm.define_native(
        sp,
        "concat",
        |vm, t, a| {
            let mut s = this_str(vm, &t)?.to_vec();
            for v in a {
                let x = vm.to_string(v)?;
                if s.len() + x.len() > vm.limits.max_string_len {
                    return Err(vm.error("RangeError", "Invalid string length".into()));
                }
                s.extend_from_slice(&x);
            }
            vm.make_str(s)
        },
        1,
    );
    vm.define_native(
        sp,
        "repeat",
        |vm, t, a| {
            let s = this_str(vm, &t)?;
            let n = vm.to_number(&arg(a, 0))?;
            if n < 0.0 || n.is_infinite() {
                throw!(
                    vm,
                    RangeError,
                    "Invalid count value: {}",
                    number_to_string(n)
                );
            }
            let n = if n.is_nan() { 0 } else { n as usize };
            if s.len().saturating_mul(n) > vm.limits.max_string_len {
                throw!(vm, RangeError, "Invalid string length");
            }
            vm.make_str(s.repeat(n))
        },
        1,
    );
    for (name, start) in [("padStart", true), ("padEnd", false)] {
        let f: NativeFn = if start {
            |vm, t, a| pad(vm, t, a, true)
        } else {
            |vm, t, a| pad(vm, t, a, false)
        };
        vm.define_native(sp, name, f, 2);
    }
    vm.define_native(
        sp,
        "at",
        |vm, t, a| {
            let s = this_str(vm, &t)?;
            let n = vm.to_number(&arg(a, 0))?;
            let n = if n.is_nan() { 0.0 } else { n.trunc() };
            let i = if n < 0.0 { s.len() as f64 + n } else { n };
            Ok(if i >= 0.0 && (i as usize) < s.len() {
                Value::Str(vec![s[i as usize]].into())
            } else {
                Value::Undefined
            })
        },
        1,
    );
    vm.define_native(sp, "replace", |vm, t, a| replace(vm, t, a, false), 2);
    vm.define_native(sp, "replaceAll", |vm, t, a| replace(vm, t, a, true), 2);
    // Annex B: String.prototype.substr (legacy). Negative start counts from the
    // end (clamped to 0); length defaults to the rest of the string; length <= 0
    // yields "". Negative length is NOT from-the-end (unlike slice).
    vm.define_native(
        sp,
        "substr",
        |vm, t, a| {
            let s = this_str(vm, &t)?;
            let len = s.len();
            let start_num = vm.to_number(&arg(a, 0))?;
            let start_num = if start_num.is_nan() {
                0.0
            } else {
                start_num.trunc()
            };
            let start = if start_num < 0.0 {
                (len as f64 + start_num).max(0.0) as usize
            } else {
                (start_num as usize).min(len)
            };
            let slen = match arg(a, 1) {
                Value::Undefined => len - start,
                v => {
                    let n = vm.to_number(&v)?;
                    let n = if n.is_nan() { 0.0 } else { n.trunc() };
                    if n <= 0.0 {
                        0
                    } else {
                        (n as usize).min(len - start)
                    }
                }
            };
            Ok(Value::Str(s[start..start + slen].to_vec().into()))
        },
        2,
    );
    // Unicode well-formedness (ES2024): a string is well-formed iff it contains no
    // lone surrogates. toWellFormed replaces each lone surrogate with U+FFFD.
    vm.define_native(
        sp,
        "isWellFormed",
        |vm, t, _| {
            let s = this_str(vm, &t)?;
            let mut i = 0;
            let mut ok = true;
            while i < s.len() {
                let c = s[i];
                if (0xD800..0xDC00).contains(&c) {
                    if i + 1 < s.len() && (0xDC00..0xE000).contains(&s[i + 1]) {
                        i += 2;
                    } else {
                        ok = false;
                        break;
                    }
                } else if (0xDC00..0xE000).contains(&c) {
                    ok = false;
                    break;
                } else {
                    i += 1;
                }
            }
            Ok(Value::Bool(ok))
        },
        0,
    );
    vm.define_native(
        sp,
        "toWellFormed",
        |vm, t, _| {
            let s = this_str(vm, &t)?;
            let mut out: Vec<u16> = Vec::with_capacity(s.len());
            let mut i = 0;
            while i < s.len() {
                let c = s[i];
                if (0xD800..0xDC00).contains(&c) {
                    if i + 1 < s.len() && (0xDC00..0xE000).contains(&s[i + 1]) {
                        out.push(c);
                        out.push(s[i + 1]);
                        i += 2;
                    } else {
                        out.push(0xFFFD);
                        i += 1;
                    }
                } else if (0xDC00..0xE000).contains(&c) {
                    out.push(0xFFFD);
                    i += 1;
                } else {
                    out.push(c);
                    i += 1;
                }
            }
            vm.make_str(out)
        },
        0,
    );
    // Annex B HTML wrapper methods: `<a>`, `<b>`, … with the argument coerced and
    // `"` in attributes escaped as `&quot;`. NativeFn is a plain fn pointer, so
    // each wrapper is a free function; the tag travels via a small table lookup
    // keyed by a per-method helper.
    fn html_wrap(
        vm: &mut Vm,
        t: Value,
        a: &[Value],
        open: &str,
        close: &str,
    ) -> Result<Value, Abrupt> {
        let s = this_str(vm, &t)?;
        let _ = a;
        let body = vm.to_string(&Value::Str(s))?;
        let mut o = String::from(open);
        for c in body.iter() {
            o.push(char::from_u32(*c as u32).unwrap_or('\u{FFFD}'));
        }
        o.push_str(close);
        vm.make_str(o.encode_utf16().collect())
    }
    fn html_attr(vm: &mut Vm, t: Value, a: &[Value], attr: &str) -> Result<Value, Abrupt> {
        let s = this_str(vm, &t)?;
        let v = vm.to_string(&arg(a, 0))?;
        let mut esc = String::new();
        for c in v.iter() {
            if *c == '"' as u16 {
                esc.push_str("&quot;");
            } else {
                esc.push(char::from_u32(*c as u32).unwrap_or('\u{FFFD}'));
            }
        }
        let body = vm.to_string(&Value::Str(s))?;
        let (tag, an) = attr.split_once(' ').unwrap();
        let mut o = format!("<{tag} {an}=\"{esc}\">");
        for c in body.iter() {
            o.push(char::from_u32(*c as u32).unwrap_or('\u{FFFD}'));
        }
        o.push_str(&format!("</{tag}>"));
        vm.make_str(o.encode_utf16().collect())
    }
    fn html_big(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
        html_wrap(vm, t, a, "<big>", "</big>")
    }
    fn html_blink(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
        html_wrap(vm, t, a, "<blink>", "</blink>")
    }
    fn html_bold(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
        html_wrap(vm, t, a, "<b>", "</b>")
    }
    fn html_fixed(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
        html_wrap(vm, t, a, "<tt>", "</tt>")
    }
    fn html_italics(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
        html_wrap(vm, t, a, "<i>", "</i>")
    }
    fn html_small(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
        html_wrap(vm, t, a, "<small>", "</small>")
    }
    fn html_strike(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
        html_wrap(vm, t, a, "<strike>", "</strike>")
    }
    fn html_sub(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
        html_wrap(vm, t, a, "<sub>", "</sub>")
    }
    fn html_sup(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
        html_wrap(vm, t, a, "<sup>", "</sup>")
    }
    fn html_anchor(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
        html_attr(vm, t, a, "a name")
    }
    fn html_link(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
        html_attr(vm, t, a, "a href")
    }
    fn html_fontcolor(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
        html_attr(vm, t, a, "font color")
    }
    fn html_fontsize(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
        html_attr(vm, t, a, "font size")
    }
    for (name, f) in [
        ("anchor", html_anchor as NativeFn),
        ("big", html_big),
        ("blink", html_blink),
        ("bold", html_bold),
        ("fixed", html_fixed),
        ("fontcolor", html_fontcolor),
        ("fontsize", html_fontsize),
        ("italics", html_italics),
        ("link", html_link),
        ("small", html_small),
        ("strike", html_strike),
        ("sub", html_sub),
        ("sup", html_sup),
    ] {
        vm.define_native(sp, name, f, 1);
    }
}

fn pad(vm: &mut Vm, t: Value, a: &[Value], start: bool) -> Result<Value, Abrupt> {
    let s = this_str(vm, &t)?;
    let n = vm.to_number(&arg(a, 0))?;
    let target = if n.is_nan() || n < 0.0 { 0 } else { n as usize };
    if target > vm.limits.max_string_len {
        throw!(vm, RangeError, "Invalid string length");
    }
    let fill = match arg(a, 1) {
        Value::Undefined => jstr(" "),
        v => vm.to_string(&v)?,
    };
    if target <= s.len() || fill.is_empty() {
        return Ok(Value::Str(s));
    }
    let need = target - s.len();
    let filler: JsStr = fill.iter().cycle().take(need).copied().collect();
    let mut out = vec![];
    if start {
        out.extend(filler);
        out.extend_from_slice(&s);
    } else {
        out.extend_from_slice(&s);
        out.extend(filler);
    }
    vm.make_str(out)
}

fn replace(vm: &mut Vm, t: Value, a: &[Value], all: bool) -> Result<Value, Abrupt> {
    let s = this_str(vm, &t)?;
    let pat = arg(a, 0);
    if let Value::Obj(_) = pat {
        throw!(
            vm,
            TypeError,
            "unsupported: replace with a non-string pattern (RegExp is not implemented)"
        );
    }
    let pat = vm.to_string(&pat)?;
    let rep = arg(a, 1);
    let func = vm.is_callable(&rep);
    let rep_s = if func { jstr("") } else { vm.to_string(&rep)? };
    if !func && rep_s.contains(&36) {
        throw!(
            vm,
            TypeError,
            "unsupported: '$' substitution patterns in replace"
        );
    }
    let mut out: JsStr = vec![];
    let mut pos = 0;
    let mut first = true;
    while let Some(i) = find_sub(&s, &pat, pos) {
        if !first && !all {
            break;
        }
        first = false;
        out.extend_from_slice(&s[pos..i]);
        if func {
            let r = vm.call(
                &rep,
                Value::Undefined,
                &[
                    Value::Str(pat.clone()),
                    Value::Num(i as f64),
                    Value::Str(s.clone()),
                ],
            )?;
            out.extend_from_slice(&vm.to_string(&r)?);
        } else {
            out.extend_from_slice(&rep_s);
        }
        pos = i + pat.len();
        if pat.is_empty() {
            if pos < s.len() {
                out.push(s[pos]);
            }
            pos += 1;
            if pos > s.len() {
                break;
            }
        }
    }
    if pos <= s.len() {
        out.extend_from_slice(&s[pos..]);
    }
    vm.make_str(out)
}

// ---------- Number ----------

fn this_num(vm: &mut Vm, t: &Value) -> Result<f64, Abrupt> {
    match crate::builtins_core::this_primitive(vm, t, "Number")? {
        Value::Num(n) => Ok(n),
        _ => unreachable!(),
    }
}

fn number_to_string_method(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let x = this_num(vm, &t)?;
    let r = match arg(a, 0) {
        Value::Undefined => 10.0,
        v => vm.to_number(&v)?.trunc(),
    };
    if !(2.0..=36.0).contains(&r) {
        throw!(vm, RangeError, "toString() radix must be between 2 and 36");
    }
    if r == 10.0 || !x.is_finite() {
        return Ok(js(&number_to_string(x)));
    }
    let radix = r as u32;
    let neg = x < 0.0;
    let x = x.abs();
    let mut int = x.trunc();
    let mut frac = x - int;
    let mut digits = vec![];
    if int == 0.0 {
        digits.push('0');
    }
    while int >= 1.0 {
        let d = (int % radix as f64) as u32;
        digits.push(std::char::from_digit(d, radix).unwrap());
        int = (int / radix as f64).trunc();
    }
    digits.reverse();
    let mut s: String = digits.into_iter().collect();
    if frac > 0.0 {
        // Approximation: emit digits until the fraction is exhausted or 52 digits (V8 uses a
        // shortest-representation algorithm here).
        s.push('.');
        let mut n = 0;
        while frac > 0.0 && n < 52 {
            frac *= radix as f64;
            let d = frac.trunc() as u32;
            s.push(std::char::from_digit(d, radix).unwrap());
            frac -= d as f64;
            n += 1;
        }
    }
    Ok(js(&if neg { format!("-{s}") } else { s }))
}

/// Number.prototype.toFixed with exact decimal expansion (ties round up, per spec).
fn number_to_fixed(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let x = this_num(vm, &t)?;
    let f = vm.to_number(&arg(a, 0))?;
    let f = if f.is_nan() { 0.0 } else { f.trunc() };
    if !(0.0..=100.0).contains(&f) {
        throw!(
            vm,
            RangeError,
            "toFixed() digits argument must be between 0 and 100"
        );
    }
    let f = f as usize;
    if !x.is_finite() || x.abs() >= 1e21 {
        return Ok(js(&number_to_string(x)));
    }
    let neg = x < 0.0;
    // Exact expansion of the binary value (f64 has at most 1074 fractional binary digits).
    let exact = format!("{:.1100}", x.abs());
    let (ip, fp) = exact.split_once('.').unwrap();
    let mut digits: Vec<u8> = ip
        .bytes()
        .chain(fp.bytes().take(f))
        .map(|b| b - b'0')
        .collect();
    let rest = &fp.as_bytes()[f..];
    let round_up = match rest.first() {
        Some(b) if *b > b'5' => true,
        Some(b'5') => true, // exactly half or more: ties round to the larger n
        _ => false,
    };
    if round_up {
        let mut i = digits.len();
        loop {
            if i == 0 {
                digits.insert(0, 1);
                break;
            }
            i -= 1;
            if digits[i] == 9 {
                digits[i] = 0;
            } else {
                digits[i] += 1;
                break;
            }
        }
    }
    let int_len = digits.len() - f;
    let mut s: String = digits[..int_len]
        .iter()
        .map(|d| (b'0' + d) as char)
        .collect();
    let s_int = s.trim_start_matches('0').to_string();
    s = if s_int.is_empty() { "0".into() } else { s_int };
    if f > 0 {
        s.push('.');
        s.extend(digits[int_len..].iter().map(|d| (b'0' + d) as char));
    }
    let zero = s.chars().all(|c| c == '0' || c == '.');
    Ok(js(&if neg && !zero { format!("-{s}") } else { s }))
}

fn parse_int(vm: &mut Vm, _t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let s = vm.to_string(&arg(a, 0))?;
    let s = trim_js(&s);
    let mut i = 0;
    let neg = s.first() == Some(&45);
    if matches!(s.first(), Some(&43) | Some(&45)) {
        i += 1;
    }
    let mut r = to_uint32(vm.to_number(&arg(a, 1))?) as i32;
    let mut strip = true;
    if r != 0 {
        if !(2..=36).contains(&r) {
            return Ok(Value::Num(f64::NAN));
        }
        if r != 16 {
            strip = false;
        }
    } else {
        r = 10;
    }
    if strip && s.len() >= i + 2 && s[i] == 48 && (s[i + 1] == 120 || s[i + 1] == 88) {
        i += 2;
        r = 16;
    }
    let mut v = 0f64;
    let mut any = false;
    while i < s.len() {
        let Some(d) = char::from_u32(s[i] as u32).and_then(|c| c.to_digit(r as u32)) else {
            break;
        };
        v = v * r as f64 + d as f64;
        any = true;
        i += 1;
    }
    if !any {
        return Ok(Value::Num(f64::NAN));
    }
    Ok(Value::Num(if neg { -v } else { v }))
}

fn parse_float(vm: &mut Vm, _t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let s = vm.to_string(&arg(a, 0))?;
    let s = String::from_utf16_lossy(trim_js(&s));
    let b = s.as_bytes();
    let mut i = 0;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    if s[i..].starts_with("Infinity") {
        return Ok(Value::Num(if b.first() == Some(&b'-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        }));
    }
    let ds = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    let mut nd = i - ds;
    if i < b.len() && b[i] == b'.' {
        let save = i;
        i += 1;
        let fs = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        nd += i - fs;
        if nd == 0 {
            i = save;
        }
    }
    if nd == 0 {
        return Ok(Value::Num(f64::NAN));
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let save = i;
        i += 1;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            i += 1;
        }
        let es = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == es {
            i = save;
        }
    }
    let t = &s[..i];
    let t = if t.ends_with('.') {
        format!("{t}0")
    } else {
        t.to_string()
    };
    let t = t.replacen("-.", "-0.", 1).replacen("+.", "0.", 1);
    let t = if t.starts_with('.') {
        format!("0{t}")
    } else {
        t
    };
    Ok(Value::Num(t.parse::<f64>().unwrap_or(f64::NAN)))
}

// ---------- Math ----------

fn install_math(vm: &mut Vm) {
    let m = vm.new_object();
    let g = vm.global;
    set_hidden(vm, g, "Math", Value::Obj(m));
    for (n, v) in [
        ("PI", std::f64::consts::PI),
        ("E", std::f64::consts::E),
        ("LN2", std::f64::consts::LN_2),
        ("LN10", std::f64::consts::LN_10),
        ("LOG2E", std::f64::consts::LOG2_E),
        ("LOG10E", std::f64::consts::LOG10_E),
        ("SQRT2", std::f64::consts::SQRT_2),
        ("SQRT1_2", std::f64::consts::FRAC_1_SQRT_2),
    ] {
        set_const(vm, m, n, Value::Num(v));
    }
    macro_rules! unary {
        ($name:expr, $f:expr) => {
            vm.define_native(
                m,
                $name,
                |vm, _, a| {
                    let x = vm.to_number(&arg(a, 0))?;
                    let f: fn(f64) -> f64 = $f;
                    Ok(Value::Num(f(x)))
                },
                1,
            );
        };
    }
    unary!("abs", f64::abs);
    unary!("floor", f64::floor);
    unary!("ceil", f64::ceil);
    unary!("trunc", f64::trunc);
    unary!("sqrt", f64::sqrt);
    unary!("cbrt", f64::cbrt);
    unary!("exp", f64::exp);
    unary!("expm1", f64::exp_m1);
    unary!("log", f64::ln);
    unary!("log1p", f64::ln_1p);
    unary!("log2", f64::log2);
    unary!("log10", f64::log10);
    unary!("sin", f64::sin);
    unary!("cos", f64::cos);
    unary!("tan", f64::tan);
    unary!("asin", f64::asin);
    unary!("acos", f64::acos);
    unary!("atan", f64::atan);
    unary!("sinh", f64::sinh);
    unary!("cosh", f64::cosh);
    unary!("tanh", f64::tanh);
    unary!("fround", |x| x as f32 as f64);
    unary!("sign", |x| if x.is_nan() || x == 0.0 {
        x
    } else {
        x.signum()
    });
    unary!("round", |x| {
        if !x.is_finite() || x == 0.0 {
            return x;
        }
        if x > 0.0 && x < 0.5 {
            return 0.0;
        }
        if (-0.5..0.0).contains(&x) {
            return -0.0;
        }
        let f = x.floor();
        if x - f >= 0.5 {
            f + 1.0
        } else {
            f
        }
    });
    vm.define_native(
        m,
        "atan2",
        |vm, _, a| {
            let y = vm.to_number(&arg(a, 0))?;
            let x = vm.to_number(&arg(a, 1))?;
            Ok(Value::Num(y.atan2(x)))
        },
        2,
    );
    vm.define_native(
        m,
        "pow",
        |vm, _, a| {
            let (x, y) = (arg(a, 0), arg(a, 1));
            vm.binary(crate::compiler::Bin::Exp, &x, &y)
        },
        2,
    );
    vm.define_native(
        m,
        "max",
        |vm, _, a| {
            let mut r = f64::NEG_INFINITY;
            for v in a {
                let n = vm.to_number(v)?;
                if n.is_nan() || r.is_nan() {
                    r = f64::NAN;
                } else if n > r || (n == 0.0 && r == 0.0 && !n.is_sign_negative()) {
                    r = n;
                }
            }
            Ok(Value::Num(r))
        },
        2,
    );
    vm.define_native(
        m,
        "min",
        |vm, _, a| {
            let mut r = f64::INFINITY;
            for v in a {
                let n = vm.to_number(v)?;
                if n.is_nan() || r.is_nan() {
                    r = f64::NAN;
                } else if n < r || (n == 0.0 && r == 0.0 && n.is_sign_negative()) {
                    r = n;
                }
            }
            Ok(Value::Num(r))
        },
        2,
    );
    vm.define_native(
        m,
        "hypot",
        |vm, _, a| {
            let mut s = 0.0f64;
            for v in a {
                let n = vm.to_number(v)?;
                s = s.hypot(n);
            }
            Ok(Value::Num(s))
        },
        2,
    );
    vm.define_native(
        m,
        "random",
        |vm, _, _| {
            // xorshift64*; not cryptographically secure (neither is Math.random).
            let mut x = vm.rng;
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            vm.rng = x;
            let v = x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11;
            Ok(Value::Num(v as f64 / (1u64 << 53) as f64))
        },
        0,
    );
}

// ---------- JSON ----------

/// JSON.parse's text parsing step (25.5.1 steps 1-8), without reviver handling.
pub(crate) fn json_parse_text(vm: &mut Vm, s: &[u16]) -> Result<Value, Abrupt> {
    let mut p = JsonP { s, i: 0 };
    p.ws();
    let v = json_value(vm, &mut p, 0)?;
    p.ws();
    if p.i != s.len() {
        throw!(
            vm,
            SyntaxError,
            "Unexpected token in JSON at position {}",
            p.i
        );
    }
    Ok(v)
}

fn install_json(vm: &mut Vm) {
    let j = vm.new_object();
    let g = vm.global;
    set_hidden(vm, g, "JSON", Value::Obj(j));
    vm.define_native(
        j,
        "stringify",
        |vm, _, a| {
            if !matches!(arg(a, 1), Value::Undefined | Value::Null) {
                throw!(vm, TypeError, "unsupported: JSON.stringify replacer");
            }
            let gap: String = match arg(a, 2) {
                Value::Num(n) => " ".repeat(n.clamp(0.0, 10.0) as usize),
                Value::Str(s) => String::from_utf16_lossy(&s).chars().take(10).collect(),
                _ => String::new(),
            };
            let mut out = String::new();
            let mut stack = vec![];
            let ok = json_ser(vm, &arg(a, 0), &mut out, &gap, "", &mut stack)?;
            Ok(if ok { js(&out) } else { Value::Undefined })
        },
        3,
    );
    vm.define_native(
        j,
        "parse",
        |vm, _, a| {
            if !matches!(arg(a, 1), Value::Undefined) {
                throw!(vm, TypeError, "unsupported: JSON.parse reviver");
            }
            let s = vm.to_string(&arg(a, 0))?;
            let mut p = JsonP { s: &s, i: 0 };
            p.ws();
            let v = json_value(vm, &mut p, 0)?;
            p.ws();
            if p.i != s.len() {
                throw!(
                    vm,
                    SyntaxError,
                    "Unexpected token in JSON at position {}",
                    p.i
                );
            }
            Ok(v)
        },
        2,
    );
}

fn json_quote(s: &[u16], out: &mut String) {
    out.push('"');
    let mut i = 0;
    while i < s.len() {
        let c = s[i];
        match c {
            0x22 => out.push_str("\\\""),
            0x5c => out.push_str("\\\\"),
            0x08 => out.push_str("\\b"),
            0x0c => out.push_str("\\f"),
            0x0a => out.push_str("\\n"),
            0x0d => out.push_str("\\r"),
            0x09 => out.push_str("\\t"),
            c if c < 0x20 => out.push_str(&format!("\\u{c:04x}")),
            0xD800..=0xDBFF if i + 1 < s.len() && (0xDC00..=0xDFFF).contains(&s[i + 1]) => {
                out.push_str(&String::from_utf16_lossy(&s[i..i + 2]));
                i += 1;
            }
            0xD800..=0xDFFF => out.push_str(&format!("\\u{c:04x}")),
            c => out.push(char::from_u32(c as u32).unwrap()),
        }
        i += 1;
    }
    out.push('"');
}

fn json_ser(
    vm: &mut Vm,
    v: &Value,
    out: &mut String,
    gap: &str,
    indent: &str,
    stack: &mut Vec<ObjRef>,
) -> Result<bool, Abrupt> {
    let mut v = v.clone();
    if let Value::Obj(_) = v {
        let tj = vm.get(&v, &key("toJSON"))?;
        if vm.is_callable(&tj) {
            v = vm.call(&tj, v.clone(), &[js("")])?;
        }
    }
    match &v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Num(n) => out.push_str(&if n.is_finite() {
            number_to_string(*n)
        } else {
            "null".into()
        }),
        Value::Str(s) => json_quote(s, out),
        Value::Undefined | Value::Empty | Value::Sym(_) => return Ok(false),
        Value::Big(_) => throw!(vm, TypeError, "Do not know how to serialize a BigInt"),
        Value::Obj(o) => {
            if vm.is_callable(&v) {
                return Ok(false);
            }
            if stack.contains(o) {
                throw!(vm, TypeError, "Converting circular structure to JSON");
            }
            if stack.len() > 1000 {
                throw!(vm, RangeError, "Maximum call stack size exceeded");
            }
            stack.push(*o);
            vm.temp_roots.push(v.clone());
            let inner = format!("{indent}{gap}");
            let (open, close) = if matches!(vm.heap.get(*o).kind, Kind::Array(_)) {
                ('[', ']')
            } else {
                ('{', '}')
            };
            out.push(open);
            let mut first = true;
            let r: Result<(), Abrupt> = (|| {
                if open == '[' {
                    let n = len(vm, *o);
                    for i in 0..n {
                        if !first {
                            out.push(',');
                        }
                        first = false;
                        if !gap.is_empty() {
                            out.push('\n');
                            out.push_str(&inner);
                        }
                        let e = elem(vm, *o, i);
                        if !json_ser(vm, &e, out, gap, &inner, stack)? {
                            out.push_str("null");
                        }
                    }
                } else {
                    for k in vm.own_keys(*o) {
                        let pv = vm.get(&v, &PKey::S(k.clone()))?;
                        let mut piece = String::new();
                        if json_ser(vm, &pv, &mut piece, gap, &inner, stack)? {
                            if !first {
                                out.push(',');
                            }
                            first = false;
                            if !gap.is_empty() {
                                out.push('\n');
                                out.push_str(&inner);
                            }
                            json_quote(&k, out);
                            out.push(':');
                            if !gap.is_empty() {
                                out.push(' ');
                            }
                            out.push_str(&piece);
                        }
                    }
                }
                Ok(())
            })();
            vm.temp_roots.pop();
            stack.pop();
            r?;
            if !first && !gap.is_empty() {
                out.push('\n');
                out.push_str(indent);
            }
            out.push(close);
        }
    }
    Ok(true)
}

struct JsonP<'a> {
    s: &'a [u16],
    i: usize,
}
impl JsonP<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && matches!(self.s[self.i], 9 | 10 | 13 | 32) {
            self.i += 1;
        }
    }
    fn peek(&self) -> Option<u16> {
        self.s.get(self.i).copied()
    }
}

fn json_value(vm: &mut Vm, p: &mut JsonP, depth: usize) -> Result<Value, Abrupt> {
    if depth > 1000 {
        throw!(vm, RangeError, "JSON nesting too deep");
    }
    let err = |vm: &mut Vm, p: &JsonP| -> Abrupt {
        vm.error(
            "SyntaxError",
            format!("Unexpected token in JSON at position {}", p.i),
        )
    };
    match p.peek() {
        Some(123) => {
            p.i += 1;
            let o = vm.new_object();
            vm.temp_roots.push(Value::Obj(o));
            p.ws();
            let r = (|| {
                if p.peek() == Some(125) {
                    p.i += 1;
                    return Ok(());
                }
                loop {
                    p.ws();
                    if p.peek() != Some(34) {
                        return Err(err(vm, p));
                    }
                    let k = json_string(vm, p)?;
                    p.ws();
                    if p.peek() != Some(58) {
                        return Err(err(vm, p));
                    }
                    p.i += 1;
                    p.ws();
                    let v = json_value(vm, p, depth + 1)?;
                    vm.heap
                        .get_mut(o)
                        .props
                        .set(PKey::S(k.into()), v, DEFAULT_FLAGS);
                    p.ws();
                    match p.peek() {
                        Some(44) => p.i += 1,
                        Some(125) => {
                            p.i += 1;
                            return Ok(());
                        }
                        _ => return Err(err(vm, p)),
                    }
                }
            })();
            vm.temp_roots.pop();
            r?;
            Ok(Value::Obj(o))
        }
        Some(91) => {
            p.i += 1;
            let a = vm.new_array(vec![]);
            vm.temp_roots.push(Value::Obj(a));
            p.ws();
            let r = (|| {
                if p.peek() == Some(93) {
                    p.i += 1;
                    return Ok(());
                }
                loop {
                    p.ws();
                    let v = json_value(vm, p, depth + 1)?;
                    items(vm, a).push(v);
                    p.ws();
                    match p.peek() {
                        Some(44) => p.i += 1,
                        Some(93) => {
                            p.i += 1;
                            return Ok(());
                        }
                        _ => return Err(err(vm, p)),
                    }
                }
            })();
            vm.temp_roots.pop();
            r?;
            Ok(Value::Obj(a))
        }
        Some(34) => Ok(Value::Str(json_string(vm, p)?.into())),
        Some(116) if p.s[p.i..].starts_with(&[116, 114, 117, 101]) => {
            p.i += 4;
            Ok(Value::Bool(true))
        }
        Some(102) if p.s[p.i..].starts_with(&[102, 97, 108, 115, 101]) => {
            p.i += 5;
            Ok(Value::Bool(false))
        }
        Some(110) if p.s[p.i..].starts_with(&[110, 117, 108, 108]) => {
            p.i += 4;
            Ok(Value::Null)
        }
        Some(c) if c == 45 || (48..=57).contains(&c) => {
            let st = p.i;
            if p.peek() == Some(45) {
                p.i += 1;
            }
            let int_start = p.i;
            while p.peek().is_some_and(|c| (48..=57).contains(&c)) {
                p.i += 1;
            }
            if p.i == int_start || (p.s[int_start] == 48 && p.i - int_start > 1) {
                return Err(err(vm, p));
            }
            if p.peek() == Some(46) {
                p.i += 1;
                let fs = p.i;
                while p.peek().is_some_and(|c| (48..=57).contains(&c)) {
                    p.i += 1;
                }
                if p.i == fs {
                    return Err(err(vm, p));
                }
            }
            if matches!(p.peek(), Some(101) | Some(69)) {
                p.i += 1;
                if matches!(p.peek(), Some(43) | Some(45)) {
                    p.i += 1;
                }
                let es = p.i;
                while p.peek().is_some_and(|c| (48..=57).contains(&c)) {
                    p.i += 1;
                }
                if p.i == es {
                    return Err(err(vm, p));
                }
            }
            let t = String::from_utf16_lossy(&p.s[st..p.i]);
            Ok(Value::Num(t.parse().unwrap_or(f64::NAN)))
        }
        _ => Err(err(vm, p)),
    }
}

fn json_string(vm: &mut Vm, p: &mut JsonP) -> Result<JsStr, Abrupt> {
    p.i += 1;
    let mut out = vec![];
    loop {
        let Some(c) = p.peek() else {
            throw!(
                vm,
                SyntaxError,
                "Unterminated string in JSON at position {}",
                p.i
            )
        };
        p.i += 1;
        match c {
            34 => return Ok(out),
            92 => {
                let Some(e) = p.peek() else {
                    throw!(vm, SyntaxError, "Bad escape in JSON")
                };
                p.i += 1;
                match e {
                    34 | 92 | 47 => out.push(e),
                    98 => out.push(8),
                    102 => out.push(12),
                    110 => out.push(10),
                    114 => out.push(13),
                    116 => out.push(9),
                    117 => {
                        if p.i + 4 > p.s.len() {
                            throw!(vm, SyntaxError, "Bad Unicode escape in JSON");
                        }
                        let h = String::from_utf16_lossy(&p.s[p.i..p.i + 4]);
                        let Ok(v) = u16::from_str_radix(&h, 16) else {
                            throw!(vm, SyntaxError, "Bad Unicode escape in JSON")
                        };
                        out.push(v);
                        p.i += 4;
                    }
                    _ => throw!(
                        vm,
                        SyntaxError,
                        "Bad escaped character in JSON at position {}",
                        p.i - 1
                    ),
                }
            }
            c if c < 0x20 => throw!(
                vm,
                SyntaxError,
                "Bad control character in string literal in JSON at position {}",
                p.i - 1
            ),
            c => out.push(c),
        }
    }
}

// ---------- console ----------

pub fn inspect(vm: &mut Vm, v: &Value, depth: usize, top: bool, seen: &mut Vec<ObjRef>) -> String {
    match v {
        Value::Big(b) => format!("{}n", b.to_string_radix(10)),
        Value::Sym(y) => format!(
            "Symbol({})",
            y.0.description
                .as_deref()
                .map(rust_string)
                .unwrap_or_default()
        ),
        Value::Str(s) if top => rust_string(s),
        Value::Str(s) => format!("'{}'", rust_string(s)),
        Value::Num(n) if *n == 0.0 && n.is_sign_negative() => "-0".into(),
        Value::Num(n) => number_to_string(*n),
        Value::Bool(b) => b.to_string(),
        Value::Undefined | Value::Empty => "undefined".into(),
        Value::Null => "null".into(),
        Value::Obj(o) => {
            let o = *o;
            if seen.contains(&o) {
                return "[Circular]".into();
            }
            if vm.is_callable(v) {
                let n = vm
                    .get(v, &key("name"))
                    .ok()
                    .and_then(|n| str_of(&n).map(|s| rust_string(s)))
                    .unwrap_or_default();
                return if n.is_empty() {
                    "[Function (anonymous)]".into()
                } else {
                    format!("[Function: {n}]")
                };
            }
            if matches!(vm.heap.get(o).kind, Kind::Error) {
                let f = vm.get(v, &key("toString"));
                if let Ok(f) = f {
                    if let Ok(Value::Str(s)) = vm.call(&f, v.clone(), &[]) {
                        return rust_string(&s);
                    }
                }
            }
            let is_arr = matches!(vm.heap.get(o).kind, Kind::Array(_));
            if depth > 2 {
                return if is_arr {
                    "[Array]".into()
                } else {
                    "[Object]".into()
                };
            }
            seen.push(o);
            let mut parts = vec![];
            if is_arr {
                let n = len(vm, o);
                let mut holes = 0;
                for i in 0..n {
                    if !has_elem(vm, o, i) {
                        holes += 1;
                        continue;
                    }
                    if holes > 0 {
                        parts.push(format!(
                            "<{holes} empty item{}>",
                            if holes > 1 { "s" } else { "" }
                        ));
                        holes = 0;
                    }
                    let e = elem(vm, o, i);
                    parts.push(inspect(vm, &e, depth + 1, false, seen));
                }
                if holes > 0 {
                    parts.push(format!(
                        "<{holes} empty item{}>",
                        if holes > 1 { "s" } else { "" }
                    ));
                }
            }
            for k in vm.own_keys(o) {
                if is_arr && array_index(&k).is_some() {
                    continue;
                }
                let pv = vm.get(v, &PKey::S(k.clone())).unwrap_or(Value::Undefined);
                let ks = rust_string(&k);
                let simple = ks
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_alphabetic() || c == '_' || c == '$')
                    && ks
                        .chars()
                        .all(|c| c.is_alphanumeric() || c == '_' || c == '$');
                let ks = if simple { ks } else { format!("'{ks}'") };
                parts.push(format!(
                    "{ks}: {}",
                    inspect(vm, &pv, depth + 1, false, seen)
                ));
            }
            seen.pop();
            if is_arr {
                if parts.is_empty() {
                    "[]".into()
                } else {
                    format!("[ {} ]", parts.join(", "))
                }
            } else if parts.is_empty() {
                "{}".into()
            } else {
                format!("{{ {} }}", parts.join(", "))
            }
        }
    }
}

fn console_log(vm: &mut Vm, _t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let mut parts = vec![];
    for v in a {
        let mut seen = vec![];
        parts.push(inspect(vm, v, 0, true, &mut seen));
    }
    vm.output.push(parts.join(" "));
    Ok(Value::Undefined)
}
