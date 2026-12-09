//! Core builtins: Symbol, primitive wrappers, Object reflection statics, Reflect,
//! remaining Error constructors. Installed after `builtins::install` (replaces earlier
//! placeholder constructors that rejected `new String()` etc.).
use crate::props::{same_value, PropDesc};
use crate::vm::*;

fn arg(a: &[Value], i: usize) -> Value {
    a.get(i).cloned().unwrap_or(Value::Undefined)
}

fn hidden(vm: &mut Vm, o: ObjRef, k: PKey, v: Value) {
    vm.heap.get_mut(o).props.define(k, v, HIDDEN);
}

fn constant(vm: &mut Vm, o: ObjRef, k: PKey, v: Value) {
    vm.heap.get_mut(o).props.define(k, v, 0);
}

fn ctor(vm: &mut Vm, name: &'static str, f: NativeFn, arity: u32, proto: ObjRef) -> ObjRef {
    let c = vm.native(name, f, arity, true);
    vm.heap
        .get_mut(c)
        .props
        .define(key("prototype"), Value::Obj(proto), 0);
    hidden(vm, proto, key("constructor"), Value::Obj(c));
    let g = vm.global;
    hidden(vm, g, key(name), Value::Obj(c));
    c
}

/// thisBooleanValue / thisNumberValue / thisStringValue / thisSymbolValue.
pub fn this_primitive(vm: &mut Vm, t: &Value, want: &str) -> Result<Value, Abrupt> {
    let ok = |v: &Value| {
        matches!(
            (v, want),
            (Value::Bool(_), "Boolean")
                | (Value::Num(_), "Number")
                | (Value::Str(_), "String")
                | (Value::Sym(_), "Symbol")
        )
    };
    if ok(t) {
        return Ok(t.clone());
    }
    if let Value::Obj(o) = t {
        if let Kind::Primitive(p) = &vm.heap.get(*o).kind {
            if ok(p) {
                return Ok(p.clone());
            }
        }
    }
    Err(vm.error(
        "TypeError",
        format!("{want}.prototype method requires that 'this' be a {want}"),
    ))
}

/// Wrap `p` into `this` (constructor call) when constructing; returns the object.
fn wrap_this(vm: &mut Vm, t: Value, p: Value) -> Value {
    if let Value::Obj(o) = t {
        vm.heap.get_mut(o).kind = Kind::Primitive(p);
        return Value::Obj(o);
    }
    p
}

pub fn install(vm: &mut Vm) {
    let (op, sp, np, bp, yp, fp, ep) = (
        vm.intr.object_proto,
        vm.intr.string_proto,
        vm.intr.number_proto,
        vm.intr.boolean_proto,
        vm.intr.symbol_proto,
        vm.intr.function_proto,
        vm.intr.error_proto,
    );
    vm.heap.get_mut(sp).kind = Kind::Primitive(js(""));
    vm.heap.get_mut(np).kind = Kind::Primitive(Value::Num(0.0));
    vm.heap.get_mut(bp).kind = Kind::Primitive(Value::Bool(false));

    // ----- wrappers -----
    let sc = ctor(
        vm,
        "String",
        |vm, t, a| {
            let constructing = vm.constructing;
            let s = match a.first() {
                None => js(""),
                Some(Value::Sym(y)) if !constructing => js(&format!(
                    "Symbol({})",
                    y.0.description
                        .as_deref()
                        .map(rust_string)
                        .unwrap_or_default()
                )),
                Some(v) => Value::Str(vm.to_string(v)?),
            };
            Ok(if constructing { wrap_this(vm, t, s) } else { s })
        },
        1,
        sp,
    );
    let old = vm.get(&Value::Obj(vm.global), &key("String")).ok();
    let _ = old;
    // Carry over String statics installed earlier (fromCharCode).
    let fcc = vm.native(
        "fromCharCode",
        |vm, _, a| {
            let mut s = vec![];
            for v in a {
                s.push(to_uint32(vm.to_number(v)?) as u16);
            }
            vm.make_str(s)
        },
        1,
        false,
    );
    hidden(vm, sc, key("fromCharCode"), Value::Obj(fcc));
    // String.raw (22.1.2.4).
    vm.define_native(
        sc,
        "raw",
        |vm, _, a| {
            let cooked = vm.to_object(&arg(a, 0))?;
            let base = vm.temp_roots.len();
            vm.temp_roots.push(Value::Obj(cooked));
            let r = (|| {
                let raw = vm.get(&Value::Obj(cooked), &key("raw"))?;
                let literals = vm.to_object(&raw)?;
                vm.temp_roots.push(Value::Obj(literals));
                let len = crate::builtins_array::length_of(vm, literals)?;
                let mut out: Vec<u16> = vec![];
                let mut i = 0f64;
                while i < len {
                    let seg = vm.get(&Value::Obj(literals), &key(&(i as u64).to_string()))?;
                    out.extend_from_slice(&vm.to_string(&seg)?);
                    if i + 1.0 >= len {
                        break;
                    }
                    if let Some(sub) = a.get(i as usize + 1) {
                        out.extend_from_slice(&vm.to_string(sub)?);
                    }
                    i += 1.0;
                }
                vm.make_str(out)
            })();
            vm.temp_roots.truncate(base);
            r
        },
        1,
    );
    vm.define_native(
        sc,
        "fromCodePoint",
        |vm, _, a| {
            let mut s = vec![];
            for v in a {
                let n = vm.to_number(v)?;
                if n.fract() != 0.0 || !(0.0..=1114111.0).contains(&n) {
                    let d = crate::value::number_to_string(n);
                    return Err(vm.error("RangeError", format!("Invalid code point {d}")));
                }
                let c = n as u32;
                if c >= 0x10000 {
                    let c = c - 0x10000;
                    s.push(0xD800 + (c >> 10) as u16);
                    s.push(0xDC00 + (c & 0x3FF) as u16);
                } else {
                    s.push(c as u16);
                }
            }
            vm.make_str(s)
        },
        1,
    );
    vm.define_native(
        sp,
        "toString",
        |vm, t, _| this_primitive(vm, &t, "String"),
        0,
    );
    vm.define_native(
        sp,
        "valueOf",
        |vm, t, _| this_primitive(vm, &t, "String"),
        0,
    );

    let nc_old = vm
        .get(&Value::Obj(vm.global), &key("Number"))
        .unwrap_or(Value::Undefined);
    let nc = ctor(
        vm,
        "Number",
        |vm, t, a| {
            let n = Value::Num(if a.is_empty() {
                0.0
            } else {
                match vm.to_numeric(&a[0])? {
                    Value::Big(b) => b.to_f64(),
                    v => vm.to_number(&v)?,
                }
            });
            Ok(if vm_constructing(vm) {
                wrap_this(vm, t, n)
            } else {
                n
            })
        },
        1,
        np,
    );
    copy_statics(vm, &nc_old, nc);
    vm.define_native(
        np,
        "valueOf",
        |vm, t, _| this_primitive(vm, &t, "Number"),
        0,
    );

    ctor(
        vm,
        "Boolean",
        |vm, t, a| {
            let b = Value::Bool(vm.truthy(&arg(a, 0)));
            Ok(if vm_constructing(vm) {
                wrap_this(vm, t, b)
            } else {
                b
            })
        },
        1,
        bp,
    );
    vm.define_native(
        bp,
        "valueOf",
        |vm, t, _| this_primitive(vm, &t, "Boolean"),
        0,
    );
    vm.define_native(
        bp,
        "toString",
        |vm, t, _| match this_primitive(vm, &t, "Boolean")? {
            Value::Bool(b) => Ok(js(if b { "true" } else { "false" })),
            _ => unreachable!(),
        },
        0,
    );

    // ----- Symbol -----
    let yc = ctor(
        vm,
        "Symbol",
        |vm, _, a| {
            if vm.constructing {
                return Err(vm.error("TypeError", "Symbol is not a constructor".into()));
            }
            let d = match arg(a, 0) {
                Value::Undefined => None,
                v => Some(vm.to_string(&v)?),
            };
            Ok(Value::Sym(new_symbol(d)))
        },
        0,
        yp,
    );
    let w = &vm.wks;
    let wk: Vec<(&str, Sym)> = vec![
        ("iterator", w.iterator.clone()),
        ("asyncIterator", w.async_iterator.clone()),
        ("hasInstance", w.has_instance.clone()),
        ("toPrimitive", w.to_primitive.clone()),
        ("toStringTag", w.to_string_tag.clone()),
        ("species", w.species.clone()),
        ("isConcatSpreadable", w.is_concat_spreadable.clone()),
        ("unscopables", w.unscopables.clone()),
        ("match", w.match_.clone()),
        ("matchAll", w.match_all.clone()),
        ("replace", w.replace.clone()),
        ("search", w.search.clone()),
        ("split", w.split.clone()),
    ];
    for (n, s) in wk {
        constant(vm, yc, key(n), Value::Sym(s));
    }
    vm.define_native(
        yc,
        "for",
        |vm, _, a| {
            let k = vm.to_string(&arg(a, 0))?;
            if let Some(s) = vm.sym_registry.get(&k) {
                return Ok(Value::Sym(s.clone()));
            }
            let s = Sym(std::rc::Rc::new(SymData {
                description: Some(k.clone()),
                registered: true,
                private: false,
            }));
            vm.sym_registry.insert(k, s.clone());
            Ok(Value::Sym(s))
        },
        1,
    );
    vm.define_native(
        yc,
        "keyFor",
        |vm, _, a| match arg(a, 0) {
            Value::Sym(s) if s.0.registered => Ok(Value::Str(s.0.description.clone().unwrap())),
            Value::Sym(_) => Ok(Value::Undefined),
            _ => Err(vm.error(
                "TypeError",
                "Symbol.keyFor: argument is not a symbol".into(),
            )),
        },
        1,
    );
    vm.define_native(
        yp,
        "toString",
        |vm, t, _| match this_primitive(vm, &t, "Symbol")? {
            Value::Sym(y) => Ok(js(&format!(
                "Symbol({})",
                y.0.description
                    .as_deref()
                    .map(rust_string)
                    .unwrap_or_default()
            ))),
            _ => unreachable!(),
        },
        0,
    );
    vm.define_native(
        yp,
        "valueOf",
        |vm, t, _| this_primitive(vm, &t, "Symbol"),
        0,
    );
    let dg = vm.native(
        "description",
        |vm, t, _| match this_primitive(vm, &t, "Symbol")? {
            Value::Sym(y) => Ok(y
                .0
                .description
                .clone()
                .map(Value::Str)
                .unwrap_or(Value::Undefined)),
            _ => unreachable!(),
        },
        0,
        false,
    );
    vm.define_accessor(yp, key("description"), Value::Obj(dg), true, CONFIGURABLE);
    let tp = vm.native(
        "[Symbol.toPrimitive]",
        |vm, t, _| this_primitive(vm, &t, "Symbol"),
        1,
        false,
    );
    let k = PKey::Y(vm.wks.to_primitive.clone());
    vm.heap
        .get_mut(yp)
        .props
        .define(k, Value::Obj(tp), CONFIGURABLE);
    let k = PKey::Y(vm.wks.to_string_tag.clone());
    vm.heap
        .get_mut(yp)
        .props
        .define(k, js("Symbol"), CONFIGURABLE);

    // ----- Function.prototype[@@hasInstance] -----
    let hi = vm.native(
        "[Symbol.hasInstance]",
        |vm, t, a| Ok(Value::Bool(vm.ordinary_has_instance(&t, &arg(a, 0))?)),
        1,
        false,
    );
    let k = PKey::Y(vm.wks.has_instance.clone());
    vm.heap.get_mut(fp).props.define(k, Value::Obj(hi), 0);

    // ----- Errors -----
    for name in ["EvalError", "URIError"] {
        let proto = vm.alloc(Some(ep), Kind::Ordinary);
        vm.host_roots.push(proto);
        let f: NativeFn = if name == "EvalError" {
            |vm, t, a| make_named_error(vm, t, a, "EvalError")
        } else {
            |vm, t, a| make_named_error(vm, t, a, "URIError")
        };
        ctor(vm, name, f, 1, proto);
        hidden(vm, proto, key("name"), js(name));
        hidden(vm, proto, key("message"), js(""));
        vm.extra_error_protos.push((name, proto));
    }

    // %ThrowTypeError%: length 0, name "", non-configurable, non-extensible (10.2.4.1).
    let tte = vm.intr.throw_type_error;
    let t = vm.heap.get_mut(tte);
    t.props.define(key("length"), Value::Num(0.0), 0);
    t.props.define(key("name"), js(""), 0);
    t.extensible = false;

    install_object_statics(vm, op);
    install_reflect(vm);
}

fn vm_constructing(vm: &Vm) -> bool {
    vm.constructing
}

fn copy_statics(vm: &mut Vm, from: &Value, to: ObjRef) {
    let Value::Obj(f) = from else { return };
    for k in vm.own_property_keys(*f) {
        if k.is_str(b"prototype".map(|c| c as u16).as_slice()) {
            continue;
        }
        let flags = vm.heap.get(*f).props.flags(&k).unwrap_or(HIDDEN);
        if let Some(v) = vm.heap.get(*f).props.get(&k).cloned() {
            vm.heap.get_mut(to).props.define(k, v, flags);
        }
    }
}

fn make_named_error(vm: &mut Vm, t: Value, a: &[Value], name: &str) -> Result<Value, Abrupt> {
    let proto = vm
        .extra_error_protos
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, p)| *p)
        .unwrap();
    let o = match (vm.constructing, &t) {
        (true, Value::Obj(o)) => *o,
        _ => vm.alloc(Some(proto), Kind::Ordinary),
    };
    vm.heap.get_mut(o).kind = Kind::Error;
    let m = arg(a, 0);
    if !matches!(m, Value::Undefined) {
        let s = vm.to_string(&m)?;
        vm.heap
            .get_mut(o)
            .props
            .define(key("message"), Value::Str(s), HIDDEN);
    }
    Ok(Value::Obj(o))
}

// ---------- Object statics ----------

fn install_object_statics(vm: &mut Vm, _op: ObjRef) {
    let oc = match vm.get(&Value::Obj(vm.global), &key("Object")) {
        Ok(Value::Obj(o)) => o,
        _ => return,
    };
    vm.define_native(
        oc,
        "freeze",
        |vm, _, a| {
            if let Value::Obj(o) = arg(a, 0) {
                vm.set_integrity_level(o, true)?;
            }
            Ok(arg(a, 0))
        },
        1,
    );
    vm.define_native(
        oc,
        "seal",
        |vm, _, a| {
            if let Value::Obj(o) = arg(a, 0) {
                vm.set_integrity_level(o, false)?;
            }
            Ok(arg(a, 0))
        },
        1,
    );
    vm.define_native(
        oc,
        "preventExtensions",
        |vm, _, a| {
            if let Value::Obj(o) = arg(a, 0) {
                if !vm.x_prevent_extensions(o)? {
                    return Err(vm.error("TypeError", "Cannot prevent extensions".into()));
                }
            }
            Ok(arg(a, 0))
        },
        1,
    );
    vm.define_native(
        oc,
        "isFrozen",
        |vm, _, a| {
            Ok(Value::Bool(match arg(a, 0) {
                Value::Obj(o) => vm.test_integrity_level(o, true)?,
                _ => true,
            }))
        },
        1,
    );
    vm.define_native(
        oc,
        "isSealed",
        |vm, _, a| {
            Ok(Value::Bool(match arg(a, 0) {
                Value::Obj(o) => vm.test_integrity_level(o, false)?,
                _ => true,
            }))
        },
        1,
    );
    vm.define_native(
        oc,
        "isExtensible",
        |vm, _, a| {
            Ok(Value::Bool(match arg(a, 0) {
                Value::Obj(o) => vm.x_is_extensible(o)?,
                _ => false,
            }))
        },
        1,
    );
    vm.define_native(
        oc,
        "getOwnPropertyNames",
        |vm, _, a| {
            let o = vm.to_object(&arg(a, 0))?;
            let ks: Vec<Value> = vm
                .x_own_property_keys(o)?
                .into_iter()
                .filter(|k| k.as_str().is_some())
                .map(|k| k.to_value())
                .collect();
            Ok(Value::Obj(vm.new_array(ks)))
        },
        1,
    );
    vm.define_native(
        oc,
        "getOwnPropertySymbols",
        |vm, _, a| {
            let o = vm.to_object(&arg(a, 0))?;
            let ks: Vec<Value> = vm
                .x_own_property_keys(o)?
                .into_iter()
                .filter(|k| k.as_str().is_none())
                .map(|k| k.to_value())
                .collect();
            Ok(Value::Obj(vm.new_array(ks)))
        },
        1,
    );
    vm.define_native(
        oc,
        "is",
        |_, _, a| {
            let (x, y) = (arg(a, 0), arg(a, 1));
            Ok(Value::Bool(same_value(&x, &y)))
        },
        2,
    );
    vm.define_native(
        oc,
        "hasOwn",
        |vm, _, a| {
            let o = vm.to_object(&arg(a, 0))?;
            let k = vm.to_key(&arg(a, 1))?;
            Ok(Value::Bool(vm.x_get_own_property(o, &k)?.is_some()))
        },
        2,
    );
    vm.define_native(oc, "defineProperties", object_define_properties, 2);
    vm.define_native(
        oc,
        "getOwnPropertyDescriptors",
        |vm, _, a| {
            let o = vm.to_object(&arg(a, 0))?;
            let out = vm.new_object();
            vm.temp_roots.push(Value::Obj(out));
            vm.temp_roots.push(Value::Obj(o));
            let r = (|| {
                for k in vm.x_own_property_keys(o)? {
                    if let Some(d) = vm.x_get_own_property(o, &k)? {
                        let d = vm.from_property_descriptor(&d);
                        vm.heap.get_mut(out).props.define(k, d, DEFAULT_FLAGS);
                    }
                }
                Ok(())
            })();
            vm.temp_roots.pop();
            vm.temp_roots.pop();
            r?;
            Ok(Value::Obj(out))
        },
        1,
    );
    // Object.create(proto, properties)
    vm.define_native(
        oc,
        "create",
        |vm, _, a| {
            let o = match arg(a, 0) {
                Value::Obj(p) => vm.alloc(Some(p), Kind::Ordinary),
                Value::Null => vm.alloc(None, Kind::Ordinary),
                _ => {
                    return Err(vm.error(
                        "TypeError",
                        "Object prototype may only be an Object or null".into(),
                    ))
                }
            };
            if !matches!(arg(a, 1), Value::Undefined) {
                vm.temp_roots.push(Value::Obj(o));
                let r = object_define_properties(vm, Value::Undefined, &[Value::Obj(o), arg(a, 1)]);
                vm.temp_roots.pop();
                r?;
            }
            Ok(Value::Obj(o))
        },
        2,
    );
    let op = vm.intr.object_proto;
    vm.define_native(
        op,
        "propertyIsEnumerable",
        |vm, t, a| {
            let k = vm.to_key(&arg(a, 0))?;
            let o = vm.to_object(&t)?;
            Ok(Value::Bool(
                vm.x_get_own_property(o, &k)?
                    .is_some_and(|d| d.enumerable == Some(true)),
            ))
        },
        1,
    );
    vm.define_native(
        op,
        "toLocaleString",
        |vm, t, _| {
            let f = vm.get(&t, &key("toString"))?;
            vm.call(&f, t, &[])
        },
        0,
    );
    // Annex B __proto__ accessor.
    let g = vm.native(
        "get __proto__",
        |vm, t, _| {
            let o = vm.to_object(&t)?;
            Ok(vm
                .x_get_prototype_of(o)?
                .map(Value::Obj)
                .unwrap_or(Value::Null))
        },
        0,
        false,
    );
    let s = vm.native(
        "set __proto__",
        |vm, t, a| {
            if matches!(t, Value::Undefined | Value::Null) {
                return Err(vm.error(
                    "TypeError",
                    "set __proto__ called on null or undefined".into(),
                ));
            }
            let (Value::Obj(o), p) = (t, arg(a, 0)) else {
                return Ok(Value::Undefined);
            };
            let p = match p {
                Value::Obj(p) => Some(p),
                Value::Null => None,
                _ => return Ok(Value::Undefined),
            };
            if !vm.x_set_prototype_of(o, p)? {
                return Err(vm.error(
                    "TypeError",
                    "Cyclic __proto__ value or non-extensible object".into(),
                ));
            }
            Ok(Value::Undefined)
        },
        1,
        false,
    );
    vm.define_accessor(op, key("__proto__"), Value::Obj(g), true, CONFIGURABLE);
    vm.define_accessor(op, key("__proto__"), Value::Obj(s), false, CONFIGURABLE);
}

/// [[SetPrototypeOf]] for ordinary objects (10.1.2.1). Returns false on failure.
pub fn set_prototype(vm: &mut Vm, o: ObjRef, p: Option<ObjRef>) -> bool {
    if vm.heap.get(o).proto == p {
        return true;
    }
    // %Object.prototype% is an immutable prototype exotic object (10.4.7).
    if o == vm.intr.object_proto {
        return false;
    }
    if !vm.heap.get(o).extensible {
        return false;
    }
    let mut cur = p;
    while let Some(c) = cur {
        if c == o {
            return false;
        }
        // A proxy's [[GetPrototypeOf]] is not ordinary: the cycle check stops there.
        if vm.is_proxy(c) {
            break;
        }
        cur = vm.heap.get(c).proto;
    }
    vm.heap.get_mut(o).proto = p;
    true
}

/// ObjectDefineProperties (20.1.2.3.1).
fn object_define_properties(vm: &mut Vm, _t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let Value::Obj(o) = arg(a, 0) else {
        return Err(vm.error(
            "TypeError",
            "Object.defineProperties called on non-object".into(),
        ));
    };
    let props = vm.to_object(&arg(a, 1))?;
    let base = vm.temp_roots.len();
    vm.temp_roots.push(Value::Obj(props));
    let r = (|| {
        let mut descs: Vec<(PKey, PropDesc)> = vec![];
        for k in vm.x_own_property_keys(props)? {
            if vm
                .x_get_own_property(props, &k)?
                .is_some_and(|d| d.enumerable == Some(true))
            {
                let dv = vm.get(&Value::Obj(props), &k)?;
                let d = vm.to_property_descriptor(&dv)?;
                for v in [&d.value, &d.get, &d.set].into_iter().flatten() {
                    vm.temp_roots.push(v.clone());
                }
                descs.push((k, d));
            }
        }
        for (k, d) in descs {
            let disp = k.display();
            if !vm.define_own_property(o, k, d)? {
                return Err(vm.error("TypeError", format!("Cannot redefine property: {disp}")));
            }
        }
        Ok(())
    })();
    vm.temp_roots.truncate(base);
    r?;
    Ok(Value::Obj(o))
}

// ---------- Reflect ----------

fn install_reflect(vm: &mut Vm) {
    let r = vm.new_object();
    let g = vm.global;
    hidden(vm, g, key("Reflect"), Value::Obj(r));
    let k = PKey::Y(vm.wks.to_string_tag.clone());
    vm.heap
        .get_mut(r)
        .props
        .define(k, js("Reflect"), CONFIGURABLE);
    fn target(vm: &mut Vm, a: &[Value]) -> Result<ObjRef, Abrupt> {
        match arg(a, 0) {
            Value::Obj(o) => Ok(o),
            _ => Err(vm.error("TypeError", "Reflect method called on non-object".into())),
        }
    }
    vm.define_native(
        r,
        "apply",
        |vm, _, a| {
            let args = list_from_array_like(vm, &arg(a, 2))?;
            vm.call(&arg(a, 0), arg(a, 1), &args)
        },
        3,
    );
    vm.define_native(
        r,
        "construct",
        |vm, _, a| {
            let args = list_from_array_like(vm, &arg(a, 1))?;
            let nt = if a.len() > 2 { a[2].clone() } else { arg(a, 0) };
            if !vm.is_constructor(&arg(a, 0)) || !vm.is_constructor(&nt) {
                return Err(vm.error(
                    "TypeError",
                    "Reflect.construct target or newTarget is not a constructor".into(),
                ));
            }
            vm.construct_with(&arg(a, 0), &args, nt, "target")
        },
        2,
    );
    vm.define_native(
        r,
        "defineProperty",
        |vm, _, a| {
            let o = target(vm, a)?;
            let k = vm.to_key(&arg(a, 1))?;
            let d = vm.to_property_descriptor(&arg(a, 2))?;
            Ok(Value::Bool(vm.define_own_property(o, k, d)?))
        },
        3,
    );
    vm.define_native(
        r,
        "deleteProperty",
        |vm, _, a| {
            let o = target(vm, a)?;
            let k = vm.to_key(&arg(a, 1))?;
            Ok(Value::Bool(vm.x_delete(o, &k)?))
        },
        2,
    );
    vm.define_native(
        r,
        "get",
        |vm, _, a| {
            let o = target(vm, a)?;
            let k = vm.to_key(&arg(a, 1))?;
            if a.len() > 2 && !strict_equals(&a[2], &Value::Obj(o)) {
                return vm.get_with_receiver(o, &k, &a[2]);
            }
            vm.get(&Value::Obj(o), &k)
        },
        2,
    );
    vm.define_native(
        r,
        "getOwnPropertyDescriptor",
        |vm, _, a| {
            let o = target(vm, a)?;
            let f = vm
                .get(&Value::Obj(vm.global), &key("Object"))
                .and_then(|oc| vm.get(&oc, &key("getOwnPropertyDescriptor")))?;
            vm.call(&f, Value::Undefined, &[Value::Obj(o), arg(a, 1)])
        },
        2,
    );
    vm.define_native(
        r,
        "getPrototypeOf",
        |vm, _, a| {
            let o = target(vm, a)?;
            Ok(vm
                .x_get_prototype_of(o)?
                .map(Value::Obj)
                .unwrap_or(Value::Null))
        },
        1,
    );
    vm.define_native(
        r,
        "setPrototypeOf",
        |vm, _, a| {
            let o = target(vm, a)?;
            let p = match arg(a, 1) {
                Value::Obj(p) => Some(p),
                Value::Null => None,
                _ => {
                    return Err(vm.error(
                        "TypeError",
                        "Object prototype may only be an Object or null".into(),
                    ))
                }
            };
            Ok(Value::Bool(vm.x_set_prototype_of(o, p)?))
        },
        2,
    );
    vm.define_native(
        r,
        "has",
        |vm, _, a| {
            let o = target(vm, a)?;
            let k = vm.to_key(&arg(a, 1))?;
            Ok(Value::Bool(vm.x_has_property(o, &k)?))
        },
        2,
    );
    vm.define_native(
        r,
        "isExtensible",
        |vm, _, a| {
            let o = target(vm, a)?;
            Ok(Value::Bool(vm.x_is_extensible(o)?))
        },
        1,
    );
    vm.define_native(
        r,
        "preventExtensions",
        |vm, _, a| {
            let o = target(vm, a)?;
            Ok(Value::Bool(vm.x_prevent_extensions(o)?))
        },
        1,
    );
    vm.define_native(
        r,
        "ownKeys",
        |vm, _, a| {
            let o = target(vm, a)?;
            let ks: Vec<Value> = vm
                .x_own_property_keys(o)?
                .into_iter()
                .map(|k| k.to_value())
                .collect();
            Ok(Value::Obj(vm.new_array(ks)))
        },
        1,
    );
    vm.define_native(
        r,
        "set",
        |vm, _, a| {
            let o = target(vm, a)?;
            let k = vm.to_key(&arg(a, 1))?;
            if a.len() > 3 && !strict_equals(&a[3], &Value::Obj(o)) {
                return Ok(Value::Bool(vm.set_with_receiver(o, k, arg(a, 2), &a[3])?));
            }
            Ok(Value::Bool(vm.set_ret(&Value::Obj(o), k, arg(a, 2))?))
        },
        3,
    );
}

/// CreateListFromArrayLike (7.3.18).
pub fn list_from_array_like(vm: &mut Vm, v: &Value) -> Result<Vec<Value>, Abrupt> {
    let Value::Obj(o) = v else {
        return Err(vm.error(
            "TypeError",
            "CreateListFromArrayLike called on non-object".into(),
        ));
    };
    if let Kind::Array(items) = &vm.heap.get(*o).kind {
        if vm.heap.get(*o).props.get(&key("0")).is_none() {
            return Ok(items
                .iter()
                .map(|v| {
                    if matches!(v, Value::Empty) {
                        Value::Undefined
                    } else {
                        v.clone()
                    }
                })
                .collect());
        }
    }
    let len = vm.get(v, &key("length"))?;
    let n = vm.to_number(&len)?;
    let n = if n.is_nan() || n <= 0.0 {
        0
    } else {
        n.min(1e7) as usize
    };
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        out.push(vm.get(v, &key(&i.to_string()))?);
    }
    Ok(out)
}
