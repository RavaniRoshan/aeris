//! RegExp constructor and prototype (ECMA-262 22.2.4-22.2.9), RegExp String Iterator, and the
//! RegExp-aware String.prototype methods (match, matchAll, replace, replaceAll, search, split).
use crate::builtins_array::{rooted, to_integer_or_infinity, to_length};
use crate::builtins_promise::species_constructor;
use crate::regexp::{self, Flags, StepLimit};
use crate::vm::*;
use std::rc::Rc;

fn arg(a: &[Value], i: usize) -> Value {
    a.get(i).cloned().unwrap_or(Value::Undefined)
}

fn type_error(vm: &mut Vm, m: &str) -> Abrupt {
    vm.error("TypeError", m.into())
}

fn s16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn regexp_ctor(vm: &Vm) -> Value {
    vm.get_own_global("RegExp")
}

pub struct RegExpState {
    pub source: Key,
    pub flags: Key,
    pub prog: Rc<regexp::Program>,
}

fn this_regexp(vm: &mut Vm, t: &Value, what: &str) -> Result<ObjRef, Abrupt> {
    match t {
        Value::Obj(o) if matches!(vm.heap.get(*o).kind, Kind::RegExp(_)) => Ok(*o),
        _ => Err(type_error(
            vm,
            &format!("RegExp.prototype.{what} requires that 'this' be a RegExp object"),
        )),
    }
}

fn compile_cached(vm: &mut Vm, p: &[u16], f: &[u16]) -> Result<Rc<regexp::Program>, Abrupt> {
    let key = (p.to_vec(), f.to_vec());
    if let Some(prog) = vm.regexp_cache.get(&key) {
        return Ok(prog.clone());
    }
    let flags = Flags::parse(f).map_err(|e| re_error(vm, e))?;
    let prog = Rc::new(regexp::compile(p, flags).map_err(|e| re_error(vm, e))?);
    if vm.regexp_cache.len() > 512 {
        vm.regexp_cache.clear();
    }
    vm.regexp_cache.insert(key, prog.clone());
    Ok(prog)
}

fn re_error(vm: &mut Vm, e: regexp::ReError) -> Abrupt {
    match e {
        regexp::ReError::Syntax(m) => vm.error("SyntaxError", m),
        regexp::ReError::Unsupported(u) => vm.error("SyntaxError", format!("unsupported: {u}")),
    }
}

/// RegExpInitialize (22.2.3.3) on an allocated object.
fn regexp_initialize(vm: &mut Vm, o: ObjRef, p: Value, f: Value) -> Result<(), Abrupt> {
    let p = if matches!(p, Value::Undefined) {
        Key::default()
    } else {
        vm.to_string(&p)?
    };
    let f = if matches!(f, Value::Undefined) {
        Key::default()
    } else {
        vm.to_string(&f)?
    };
    let prog = compile_cached(vm, &p, &f)?;
    vm.heap.get_mut(o).kind = Kind::RegExp(Box::new(RegExpState {
        source: p,
        flags: f,
        prog,
    }));
    vm.set_strict(&Value::Obj(o), key("lastIndex"), Value::Num(0.0))?;
    Ok(())
}

/// RegExpAlloc (22.2.3.2): ordinary object with a lastIndex data property.
fn regexp_alloc(vm: &mut Vm, nt: &Value) -> Result<ObjRef, Abrupt> {
    let default = vm.regexp_proto.unwrap();
    let proto = vm.proto_from_ctor(nt, default)?;
    let o = vm.alloc(Some(proto), Kind::Ordinary);
    vm.heap
        .get_mut(o)
        .props
        .define(key("lastIndex"), Value::Undefined, WRITABLE);
    Ok(o)
}

/// RegExpCreate (22.2.3.1) with %RegExp%.
pub fn regexp_create(vm: &mut Vm, p: Value, f: Value) -> Result<Value, Abrupt> {
    let c = regexp_ctor(vm);
    let o = regexp_alloc(vm, &c)?;
    rooted(vm, &[Value::Obj(o)], |vm| {
        regexp_initialize(vm, o, p, f)?;
        Ok(Value::Obj(o))
    })
}

/// Regular expression literal evaluation (13.2.7.3): a fresh object per evaluation.
pub fn regexp_literal(vm: &mut Vm, p: &[u16], f: &[u16]) -> Result<Value, Abrupt> {
    regexp_create(
        vm,
        Value::Str(p.to_vec().into()),
        Value::Str(f.to_vec().into()),
    )
}

/// IsRegExp (7.2.8).
fn is_regexp(vm: &mut Vm, v: &Value) -> Result<bool, Abrupt> {
    let Value::Obj(o) = v else { return Ok(false) };
    let m = vm.get(v, &PKey::Y(vm.wks.match_.clone()))?;
    if !matches!(m, Value::Undefined) {
        return Ok(vm.truthy(&m));
    }
    Ok(matches!(vm.heap.get(*o).kind, Kind::RegExp(_)))
}

fn advance(s: &[u16], i: usize, unicode: bool) -> usize {
    if !unicode || i + 1 >= s.len() {
        return i + 1;
    }
    if (0xD800..0xDC00).contains(&s[i]) && (0xDC00..0xE000).contains(&s[i + 1]) {
        i + 2
    } else {
        i + 1
    }
}

/// RegExpBuiltinExec (22.2.7.2).
fn builtin_exec(vm: &mut Vm, r: ObjRef, s: Key) -> Result<Value, Abrupt> {
    let base = vm.temp_roots.len();
    let res = builtin_exec_inner(vm, r, s);
    vm.temp_roots.truncate(base);
    res
}

fn builtin_exec_inner(vm: &mut Vm, r: ObjRef, s: Key) -> Result<Value, Abrupt> {
    let li = vm.get(&Value::Obj(r), &key("lastIndex"))?;
    let mut last = to_length(vm, &li)? as usize;
    let prog = match &vm.heap.get(r).kind {
        Kind::RegExp(st) => st.prog.clone(),
        _ => unreachable!(),
    };
    let f = prog.flags;
    let global_or_sticky = f.global || f.sticky;
    if !global_or_sticky {
        last = 0;
    }
    let full_unicode = f.umode();
    let mut limit = StepLimit {
        remaining: vm.regexp_step_budget(),
    };
    let caps = loop {
        if last > s.len() {
            if global_or_sticky {
                vm.set_strict(&Value::Obj(r), key("lastIndex"), Value::Num(0.0))?;
            }
            return Ok(Value::Null);
        }
        let m = prog.match_at(&s, last, &mut limit).map_err(|_| {
            Abrupt::Terminate("execution budget exhausted (regular expression backtracking)".into())
        })?;
        match m {
            Some(c) => break c,
            None => {
                if f.sticky {
                    vm.set_strict(&Value::Obj(r), key("lastIndex"), Value::Num(0.0))?;
                    return Ok(Value::Null);
                }
                last = advance(&s, last, full_unicode);
            }
        }
    };
    let (start, end) = (caps[0].unwrap(), caps[1].unwrap());
    if global_or_sticky {
        vm.set_strict(&Value::Obj(r), key("lastIndex"), Value::Num(end as f64))?;
    }
    let n = prog.ncaps;
    let mut items = Vec::with_capacity(n + 1);
    for i in 0..=n {
        items.push(match (caps[2 * i], caps[2 * i + 1]) {
            (Some(a), Some(b)) => Value::Str(s[a..b].to_vec().into()),
            _ => Value::Undefined,
        });
    }
    let a = vm.new_array(items);
    vm.temp_roots.push(Value::Obj(a));
    let h = vm.heap.get_mut(a);
    h.props
        .set(key("index"), Value::Num(start as f64), DEFAULT_FLAGS);
    h.props
        .set(key("input"), Value::Str(s.clone()), DEFAULT_FLAGS);
    let groups = if prog.names.is_empty() {
        Value::Undefined
    } else {
        let g = vm.alloc(None, Kind::Ordinary);
        for (name, _) in &prog.names {
            let k = key(name);
            if vm.heap.get(g).props.get(&k).is_some() {
                continue;
            }
            // Duplicate names: the participating group provides the value.
            let v = prog
                .names
                .iter()
                .filter(|(n2, _)| n2 == name)
                .find_map(|(_, i)| match (caps[2 * i], caps[2 * i + 1]) {
                    (Some(x), Some(y)) => Some(Value::Str(s[x..y].to_vec().into())),
                    _ => None,
                })
                .unwrap_or(Value::Undefined);
            vm.heap.get_mut(g).props.set(k, v, DEFAULT_FLAGS);
        }
        Value::Obj(g)
    };
    vm.heap
        .get_mut(a)
        .props
        .set(key("groups"), groups.clone(), DEFAULT_FLAGS);
    if f.has_indices {
        let mut pairs = vec![];
        for i in 0..=n {
            pairs.push(match (caps[2 * i], caps[2 * i + 1]) {
                (Some(x), Some(y)) => {
                    Value::Obj(vm.new_array(vec![Value::Num(x as f64), Value::Num(y as f64)]))
                }
                _ => Value::Undefined,
            });
            if let Some(Value::Obj(p)) = pairs.last() {
                vm.temp_roots.push(Value::Obj(*p));
            }
        }
        let ind = vm.new_array(pairs.clone());
        vm.temp_roots.push(Value::Obj(ind));
        let ig = if prog.names.is_empty() {
            Value::Undefined
        } else {
            let g = vm.alloc(None, Kind::Ordinary);
            for (name, _) in &prog.names {
                let k = key(name);
                if vm.heap.get(g).props.get(&k).is_some() {
                    continue;
                }
                let v = prog
                    .names
                    .iter()
                    .filter(|(n2, _)| n2 == name)
                    .find_map(|(_, i)| match &pairs[*i] {
                        Value::Undefined => None,
                        v => Some(v.clone()),
                    })
                    .unwrap_or(Value::Undefined);
                vm.heap.get_mut(g).props.set(k, v, DEFAULT_FLAGS);
            }
            Value::Obj(g)
        };
        vm.heap
            .get_mut(ind)
            .props
            .set(key("groups"), ig, DEFAULT_FLAGS);
        vm.heap
            .get_mut(a)
            .props
            .set(key("indices"), Value::Obj(ind), DEFAULT_FLAGS);
    }
    Ok(Value::Obj(a))
}

/// RegExpExec (22.2.7.1).
pub fn regexp_exec(vm: &mut Vm, r: &Value, s: Key) -> Result<Value, Abrupt> {
    let exec = vm.get(r, &key("exec"))?;
    if vm.is_callable(&exec) {
        let res = vm.call(&exec, r.clone(), &[Value::Str(s)])?;
        if !matches!(res, Value::Obj(_) | Value::Null) {
            return Err(type_error(
                vm,
                "RegExp exec method returned something other than an Object or null",
            ));
        }
        return Ok(res);
    }
    let o = this_regexp(vm, r, "exec")?;
    builtin_exec(vm, o, s)
}

fn flags_string(vm: &mut Vm, r: &Value) -> Result<Key, Abrupt> {
    let f = vm.get(r, &key("flags"))?;
    vm.to_string(&f)
}

/// GetSubstitution (22.1.3.19.1).
pub fn get_substitution(
    vm: &mut Vm,
    matched: &[u16],
    s: &[u16],
    position: usize,
    captures: &[Value],
    named: &Value,
    template: &[u16],
) -> Result<Vec<u16>, Abrupt> {
    let mut out = vec![];
    let mut i = 0;
    let d = |c: u16| (0x30..=0x39).contains(&c);
    let max = vm.limits.max_string_len;
    while i < template.len() {
        if out.len() > max {
            return Err(vm.error("RangeError", "Invalid string length".into()));
        }
        let c = template[i];
        if c != b'$' as u16 || i + 1 >= template.len() {
            out.push(c);
            i += 1;
            continue;
        }
        let n = template[i + 1];
        match n {
            0x24 => {
                out.push(0x24);
                i += 2;
            }
            0x60 => {
                out.extend_from_slice(&s[..position.min(s.len())]);
                i += 2;
            }
            0x26 => {
                out.extend_from_slice(matched);
                i += 2;
            }
            0x27 => {
                let tail = (position + matched.len()).min(s.len());
                out.extend_from_slice(&s[tail..]);
                i += 2;
            }
            _ if d(n) => {
                let two = i + 2 < template.len() && d(template[i + 2]);
                let mut digits = if two { 2 } else { 1 };
                let mut index = (n - 0x30) as usize;
                if two {
                    index = index * 10 + (template[i + 2] - 0x30) as usize;
                }
                let m = captures.len();
                if index > m && digits == 2 {
                    digits = 1;
                    index = (n - 0x30) as usize;
                }
                if (1..=m).contains(&index) {
                    if let Value::Str(cs) = &captures[index - 1] {
                        out.extend_from_slice(cs);
                    }
                } else {
                    out.extend_from_slice(&template[i..i + 1 + digits]);
                }
                i += 1 + digits;
            }
            0x3c => {
                let gt = template[i..].iter().position(|&c| c == b'>' as u16);
                match (gt, named) {
                    (Some(g), Value::Obj(_)) => {
                        let name = template[i + 2..i + g].to_vec();
                        let v = vm.get(named, &PKey::S(name.into()))?;
                        if !matches!(v, Value::Undefined) {
                            out.extend_from_slice(&vm.to_string(&v)?);
                        }
                        i += g + 1;
                    }
                    _ => {
                        out.extend_from_slice(&[0x24, 0x3c]);
                        i += 2;
                    }
                }
            }
            _ => {
                out.push(0x24);
                i += 1;
            }
        }
    }
    Ok(out)
}

fn index_of(h: &[u16], n: &[u16], from: usize) -> Option<usize> {
    if n.is_empty() {
        return (from <= h.len()).then_some(from);
    }
    if n.len() > h.len() {
        return None;
    }
    (from..=h.len() - n.len()).find(|&i| &h[i..i + n.len()] == n)
}

fn require_coercible(vm: &mut Vm, t: &Value, what: &str) -> Result<(), Abrupt> {
    if matches!(t, Value::Undefined | Value::Null) {
        return Err(type_error(
            vm,
            &format!("String.prototype.{what} called on null or undefined"),
        ));
    }
    Ok(())
}

fn get_method(vm: &mut Vm, v: &Value, k: PKey) -> Result<Option<Value>, Abrupt> {
    crate::builtins_array::get_method(vm, v, &k)
}

pub fn install(vm: &mut Vm) {
    let op = vm.intr.object_proto;
    let proto = vm.alloc(Some(op), Kind::Ordinary);
    vm.regexp_proto = Some(proto);
    vm.host_roots.push(proto);
    let ctor = vm.native(
        "RegExp",
        |vm, t, a| {
            let pattern = arg(a, 0);
            let flags = arg(a, 1);
            let constructing = vm.constructing;
            let pattern_is_re = is_regexp(vm, &pattern)?;
            let nt = regexp_ctor(vm);
            if !constructing && pattern_is_re && matches!(flags, Value::Undefined) {
                let pc = vm.get(&pattern, &key("constructor"))?;
                if crate::props::same_value(&pc, &nt) {
                    return Ok(pattern);
                }
            }
            let (p, f) = match &pattern {
                Value::Obj(po) if matches!(vm.heap.get(*po).kind, Kind::RegExp(_)) => {
                    let Kind::RegExp(st) = &vm.heap.get(*po).kind else {
                        unreachable!()
                    };
                    let p = Value::Str(st.source.clone());
                    let f = if matches!(flags, Value::Undefined) {
                        Value::Str(st.flags.clone())
                    } else {
                        flags
                    };
                    (p, f)
                }
                _ if pattern_is_re => {
                    let p = vm.get(&pattern, &key("source"))?;
                    let f = if matches!(flags, Value::Undefined) {
                        vm.get(&pattern, &key("flags"))?
                    } else {
                        flags
                    };
                    (p, f)
                }
                _ => (pattern, flags),
            };
            let o = if constructing {
                // `this` was allocated by [[Construct]]: give it the RegExp shape.
                let Value::Obj(o) = t else { unreachable!() };
                vm.heap
                    .get_mut(o)
                    .props
                    .define(key("lastIndex"), Value::Undefined, WRITABLE);
                o
            } else {
                regexp_alloc(vm, &nt)?
            };
            rooted(vm, &[Value::Obj(o), p.clone(), f.clone()], |vm| {
                regexp_initialize(vm, o, p, f)?;
                Ok(Value::Obj(o))
            })
        },
        2,
        true,
    );
    vm.host_roots.push(ctor);
    vm.heap
        .get_mut(ctor)
        .props
        .define(key("prototype"), Value::Obj(proto), 0);
    vm.heap
        .get_mut(proto)
        .props
        .define(key("constructor"), Value::Obj(ctor), HIDDEN);
    let g = vm.global;
    vm.heap
        .get_mut(g)
        .props
        .define(key("RegExp"), Value::Obj(ctor), HIDDEN);
    let sp = vm.native("get [Symbol.species]", |_, t, _| Ok(t), 0, false);
    let k = PKey::Y(vm.wks.species.clone());
    vm.define_accessor(ctor, k, Value::Obj(sp), true, CONFIGURABLE);
    vm.define_native(
        ctor,
        "escape",
        |vm, _, a| match arg(a, 0) {
            Value::Str(s) => vm.make_str(regexp_escape(&s)),
            _ => Err(vm.error("TypeError", "RegExp.escape requires a string".into())),
        },
        1,
    );

    vm.define_native(
        proto,
        "exec",
        |vm, t, a| {
            let r = this_regexp(vm, &t, "exec")?;
            let s = vm.to_string(&arg(a, 0))?;
            builtin_exec(vm, r, s)
        },
        1,
    );
    vm.define_native(
        proto,
        "test",
        |vm, t, a| {
            if !matches!(t, Value::Obj(_)) {
                return Err(type_error(
                    vm,
                    "RegExp.prototype.test called on incompatible receiver",
                ));
            }
            let s = vm.to_string(&arg(a, 0))?;
            let r = regexp_exec(vm, &t, s)?;
            Ok(Value::Bool(!matches!(r, Value::Null)))
        },
        1,
    );
    vm.define_native(
        proto,
        "toString",
        |vm, t, _| {
            if !matches!(t, Value::Obj(_)) {
                return Err(type_error(
                    vm,
                    "RegExp.prototype.toString called on incompatible receiver",
                ));
            }
            let src = vm.get(&t, &key("source"))?;
            let src = vm.to_string(&src)?;
            let fl = flags_string(vm, &t)?;
            let mut out = vec![b'/' as u16];
            out.extend_from_slice(&src);
            out.push(b'/' as u16);
            out.extend_from_slice(&fl);
            vm.make_str(out)
        },
        0,
    );
    vm.define_native(
        proto,
        "compile",
        |vm, t, a| {
            let o = this_regexp(vm, &t, "compile")?;
            let (p, f) = match arg(a, 0) {
                Value::Obj(po) if matches!(vm.heap.get(po).kind, Kind::RegExp(_)) => {
                    if !matches!(arg(a, 1), Value::Undefined) {
                        return Err(type_error(
                            vm,
                            "Cannot supply flags when constructing one RegExp from another",
                        ));
                    }
                    let Kind::RegExp(st) = &vm.heap.get(po).kind else {
                        unreachable!()
                    };
                    (Value::Str(st.source.clone()), Value::Str(st.flags.clone()))
                }
                p => (p, arg(a, 1)),
            };
            regexp_initialize(vm, o, p, f)?;
            Ok(Value::Obj(o))
        },
        2,
    );
    // Flag accessors (22.2.6.4 etc.).
    let flag_getters: [(&'static str, NativeFn); 8] = [
        ("hasIndices", |vm, t, _| {
            flag_get(vm, t, |f| f.has_indices, "hasIndices")
        }),
        ("global", |vm, t, _| flag_get(vm, t, |f| f.global, "global")),
        ("ignoreCase", |vm, t, _| {
            flag_get(vm, t, |f| f.ignore_case, "ignoreCase")
        }),
        ("multiline", |vm, t, _| {
            flag_get(vm, t, |f| f.multiline, "multiline")
        }),
        ("dotAll", |vm, t, _| {
            flag_get(vm, t, |f| f.dot_all, "dotAll")
        }),
        ("unicode", |vm, t, _| {
            flag_get(vm, t, |f| f.unicode, "unicode")
        }),
        ("unicodeSets", |vm, t, _| {
            flag_get(vm, t, |f| f.unicode_sets, "unicodeSets")
        }),
        ("sticky", |vm, t, _| flag_get(vm, t, |f| f.sticky, "sticky")),
    ];
    let names = [
        "get hasIndices",
        "get global",
        "get ignoreCase",
        "get multiline",
        "get dotAll",
        "get unicode",
        "get unicodeSets",
        "get sticky",
    ];
    for ((n, f), gn) in flag_getters.into_iter().zip(names) {
        let g = vm.native(gn, f, 0, false);
        vm.define_accessor(proto, key(n), Value::Obj(g), true, CONFIGURABLE);
    }
    let g = vm.native(
        "get flags",
        |vm, t, _| {
            if !matches!(t, Value::Obj(_)) {
                return Err(type_error(
                    vm,
                    "RegExp.prototype.flags getter called on non-object",
                ));
            }
            let mut out = vec![];
            for (c, n) in [
                ('d', "hasIndices"),
                ('g', "global"),
                ('i', "ignoreCase"),
                ('m', "multiline"),
                ('s', "dotAll"),
                ('u', "unicode"),
                ('v', "unicodeSets"),
                ('y', "sticky"),
            ] {
                let v = vm.get(&t, &key(n))?;
                if vm.truthy(&v) {
                    out.push(c as u16);
                }
            }
            vm.make_str(out)
        },
        0,
        false,
    );
    vm.define_accessor(proto, key("flags"), Value::Obj(g), true, CONFIGURABLE);
    let g = vm.native(
        "get source",
        |vm, t, _| {
            let Value::Obj(o) = &t else {
                return Err(type_error(
                    vm,
                    "RegExp.prototype.source getter called on non-object",
                ));
            };
            match &vm.heap.get(*o).kind {
                Kind::RegExp(st) => Ok(Value::Str(escape_pattern(&st.source).into())),
                _ if Some(*o) == vm.regexp_proto => Ok(js("(?:)")),
                _ => Err(type_error(
                    vm,
                    "RegExp.prototype.source getter called on non-RegExp object",
                )),
            }
        },
        0,
        false,
    );
    vm.define_accessor(proto, key("source"), Value::Obj(g), true, CONFIGURABLE);

    let sym = |vm: &Vm, f: fn(&WellKnown) -> Sym| PKey::Y(f(&vm.wks));
    let k = sym(vm, |w| w.match_.clone());
    let f = vm.native("[Symbol.match]", symbol_match, 1, false);
    vm.heap
        .get_mut(proto)
        .props
        .define(k, Value::Obj(f), HIDDEN);
    let k = sym(vm, |w| w.match_all.clone());
    let f = vm.native("[Symbol.matchAll]", symbol_match_all, 1, false);
    vm.heap
        .get_mut(proto)
        .props
        .define(k, Value::Obj(f), HIDDEN);
    let k = sym(vm, |w| w.replace.clone());
    let f = vm.native("[Symbol.replace]", symbol_replace, 2, false);
    vm.heap
        .get_mut(proto)
        .props
        .define(k, Value::Obj(f), HIDDEN);
    let k = sym(vm, |w| w.search.clone());
    let f = vm.native("[Symbol.search]", symbol_search, 1, false);
    vm.heap
        .get_mut(proto)
        .props
        .define(k, Value::Obj(f), HIDDEN);
    let k = sym(vm, |w| w.split.clone());
    let f = vm.native("[Symbol.split]", symbol_split, 2, false);
    vm.heap
        .get_mut(proto)
        .props
        .define(k, Value::Obj(f), HIDDEN);

    // %RegExpStringIteratorPrototype%
    let ip = vm.intr.iterator_proto;
    let rip = vm.alloc(Some(ip), Kind::Ordinary);
    vm.host_roots.push(rip);
    vm.regexp_iter_proto = Some(rip);
    vm.define_native(rip, "next", regexp_iter_next, 0);
    let k = PKey::Y(vm.wks.to_string_tag.clone());
    vm.heap
        .get_mut(rip)
        .props
        .define(k, js("RegExp String Iterator"), CONFIGURABLE);

    install_string_methods(vm);
}

fn flag_get(vm: &mut Vm, t: Value, f: fn(&Flags) -> bool, name: &str) -> Result<Value, Abrupt> {
    let Value::Obj(o) = &t else {
        return Err(type_error(
            vm,
            &format!("RegExp.prototype.{name} getter called on non-object"),
        ));
    };
    match &vm.heap.get(*o).kind {
        Kind::RegExp(st) => Ok(Value::Bool(f(&st.prog.flags))),
        _ if Some(*o) == vm.regexp_proto => Ok(Value::Undefined),
        _ => Err(type_error(
            vm,
            &format!("RegExp.prototype.{name} getter called on non-RegExp object"),
        )),
    }
}

/// EscapeRegExpPattern (22.2.6.13.1).
fn escape_pattern(src: &[u16]) -> Vec<u16> {
    if src.is_empty() {
        return s16("(?:)");
    }
    let mut out = vec![];
    let mut in_class = false;
    let mut i = 0;
    while i < src.len() {
        let c = src[i];
        match c {
            0x5c => {
                out.push(c);
                if let Some(&n) = src.get(i + 1) {
                    match n {
                        0x0a => out.extend_from_slice(&s16("n")),
                        0x0d => out.extend_from_slice(&s16("r")),
                        0x2028 => out.extend_from_slice(&s16("u2028")),
                        0x2029 => out.extend_from_slice(&s16("u2029")),
                        _ => out.push(n),
                    }
                    i += 1;
                }
            }
            0x2f if !in_class => out.extend_from_slice(&s16("\\/")),
            0x0a => out.extend_from_slice(&s16("\\n")),
            0x0d => out.extend_from_slice(&s16("\\r")),
            0x2028 => out.extend_from_slice(&s16("\\u2028")),
            0x2029 => out.extend_from_slice(&s16("\\u2029")),
            0x5b => {
                in_class = true;
                out.push(c);
            }
            0x5d => {
                in_class = false;
                out.push(c);
            }
            _ => out.push(c),
        }
        i += 1;
    }
    out
}

fn this_obj(vm: &mut Vm, t: &Value, what: &str) -> Result<(), Abrupt> {
    if !matches!(t, Value::Obj(_)) {
        return Err(type_error(
            vm,
            &format!("RegExp.prototype[{what}] called on a non-object"),
        ));
    }
    Ok(())
}

fn has_flag(f: &[u16], c: char) -> bool {
    f.contains(&(c as u16))
}

fn set_last_index(vm: &mut Vm, r: &Value, v: f64) -> Result<(), Abrupt> {
    vm.set_strict(r, key("lastIndex"), Value::Num(v))
}

fn last_index(vm: &mut Vm, r: &Value) -> Result<usize, Abrupt> {
    let li = vm.get(r, &key("lastIndex"))?;
    Ok(to_length(vm, &li)? as usize)
}

/// RegExp.prototype[@@match] (22.2.6.8).
fn symbol_match(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    this_obj(vm, &t, "Symbol.match")?;
    let s = vm.to_string(&arg(a, 0))?;
    let fl = flags_string(vm, &t)?;
    if !has_flag(&fl, 'g') {
        return regexp_exec(vm, &t, s);
    }
    let full_unicode = has_flag(&fl, 'u') || has_flag(&fl, 'v');
    set_last_index(vm, &t, 0.0)?;
    let arr = vm.new_array(vec![]);
    rooted(vm, &[Value::Obj(arr), t.clone()], |vm| {
        let mut n = 0;
        loop {
            let r = regexp_exec(vm, &t, s.clone())?;
            if matches!(r, Value::Null) {
                return Ok(if n == 0 { Value::Null } else { Value::Obj(arr) });
            }
            vm.temp_roots.push(r.clone());
            let m = vm.get(&r, &key("0"))?;
            let ms = vm.to_string(&m)?;
            vm.temp_roots.pop();
            if let Kind::Array(items) = &mut vm.heap.get_mut(arr).kind {
                items.push(Value::Str(ms.clone()));
            }
            n += 1;
            if ms.is_empty() {
                let li = last_index(vm, &t)?;
                set_last_index(vm, &t, advance(&s, li, full_unicode) as f64)?;
            }
        }
    })
}

/// RegExp.prototype[@@matchAll] (22.2.6.9).
fn symbol_match_all(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    this_obj(vm, &t, "Symbol.matchAll")?;
    let s = vm.to_string(&arg(a, 0))?;
    let rc = regexp_ctor(vm);
    let c = species_constructor(vm, &t, rc)?;
    let fl = flags_string(vm, &t)?;
    let matcher = vm.construct(
        &c,
        &[t.clone(), Value::Str(fl.clone())],
        "RegExp species constructor",
    )?;
    rooted(vm, std::slice::from_ref(&matcher), |vm| {
        let li = last_index(vm, &t)?;
        set_last_index(vm, &matcher, li as f64)?;
        let p = vm.regexp_iter_proto;
        let it = vm.alloc(
            p,
            Kind::RegExpIter {
                rx: matcher.clone(),
                s: s.clone(),
                global: has_flag(&fl, 'g'),
                unicode: has_flag(&fl, 'u') || has_flag(&fl, 'v'),
                done: false,
            },
        );
        Ok(Value::Obj(it))
    })
}

fn regexp_iter_next(vm: &mut Vm, t: Value, _a: &[Value]) -> Result<Value, Abrupt> {
    let Value::Obj(it) = t else {
        return Err(type_error(vm, "next called on incompatible receiver"));
    };
    let (rx, s, global, unicode, done) = match &vm.heap.get(it).kind {
        Kind::RegExpIter {
            rx,
            s,
            global,
            unicode,
            done,
        } => (rx.clone(), s.clone(), *global, *unicode, *done),
        _ => return Err(type_error(vm, "next called on incompatible receiver")),
    };
    if done {
        return Ok(crate::builtins_array::iter_result(
            vm,
            Value::Undefined,
            true,
        ));
    }
    let set_done = |vm: &mut Vm| {
        if let Kind::RegExpIter { done, .. } = &mut vm.heap.get_mut(it).kind {
            *done = true;
        }
    };
    let m = regexp_exec(vm, &rx, s.clone())?;
    if matches!(m, Value::Null) {
        set_done(vm);
        return Ok(crate::builtins_array::iter_result(
            vm,
            Value::Undefined,
            true,
        ));
    }
    if !global {
        set_done(vm);
        return Ok(crate::builtins_array::iter_result(vm, m, false));
    }
    rooted(vm, std::slice::from_ref(&m), |vm| {
        let ms = vm.get(&m, &key("0"))?;
        let ms = vm.to_string(&ms)?;
        if ms.is_empty() {
            let li = last_index(vm, &rx)?;
            set_last_index(vm, &rx, advance(&s, li, unicode) as f64)?;
        }
        Ok(crate::builtins_array::iter_result(vm, m.clone(), false))
    })
}

/// RegExp.prototype[@@replace] (22.2.6.11).
fn symbol_replace(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    this_obj(vm, &t, "Symbol.replace")?;
    let s = vm.to_string(&arg(a, 0))?;
    let mut rv = arg(a, 1);
    let functional = vm.is_callable(&rv);
    if !functional {
        rv = Value::Str(vm.to_string(&rv)?);
    }
    let fl = flags_string(vm, &t)?;
    let global = has_flag(&fl, 'g');
    let full_unicode = has_flag(&fl, 'u') || has_flag(&fl, 'v');
    if global {
        set_last_index(vm, &t, 0.0)?;
    }
    let roots_base = vm.temp_roots.len();
    vm.temp_roots.push(rv.clone());
    let r = (|| {
        let mut results = vec![];
        loop {
            let r = regexp_exec(vm, &t, s.clone())?;
            if matches!(r, Value::Null) {
                break;
            }
            vm.temp_roots.push(r.clone());
            results.push(r.clone());
            if !global {
                break;
            }
            let m = vm.get(&r, &key("0"))?;
            let ms = vm.to_string(&m)?;
            if ms.is_empty() {
                let li = last_index(vm, &t)?;
                set_last_index(vm, &t, advance(&s, li, full_unicode) as f64)?;
            }
        }
        let mut acc: Vec<u16> = vec![];
        let mut next_pos = 0usize;
        for r in results {
            let n = crate::builtins_array::length_of(
                vm,
                match &r {
                    Value::Obj(o) => *o,
                    _ => unreachable!(),
                },
            )?;
            let ncaps = (n - 1.0).max(0.0) as usize;
            let m = vm.get(&r, &key("0"))?;
            let matched = vm.to_string(&m)?;
            let pv = vm.get(&r, &key("index"))?;
            let pos = to_integer_or_infinity(vm, &pv)?.clamp(0.0, s.len() as f64) as usize;
            let mut caps = vec![];
            for i in 1..=ncaps {
                let c = vm.get(&r, &key(&i.to_string()))?;
                let c = if matches!(c, Value::Undefined) {
                    c
                } else {
                    Value::Str(vm.to_string(&c)?)
                };
                vm.temp_roots.push(c.clone());
                caps.push(c);
            }
            let mut named = vm.get(&r, &key("groups"))?;
            let replacement = if functional {
                let mut args = vec![Value::Str(matched.clone())];
                args.extend(caps.iter().cloned());
                args.push(Value::Num(pos as f64));
                args.push(Value::Str(s.clone()));
                if !matches!(named, Value::Undefined) {
                    args.push(named.clone());
                }
                let v = vm.call(&rv, Value::Undefined, &args)?;
                vm.to_string(&v)?.to_vec()
            } else {
                if !matches!(named, Value::Undefined) {
                    named = Value::Obj(vm.to_object(&named)?);
                    vm.temp_roots.push(named.clone());
                }
                let Value::Str(tpl) = &rv else { unreachable!() };
                let tpl = tpl.clone();
                get_substitution(vm, &matched, &s, pos, &caps, &named, &tpl)?
            };
            if pos >= next_pos {
                if acc.len() + (pos - next_pos) + replacement.len() > vm.limits.max_string_len {
                    return Err(vm.error("RangeError", "Invalid string length".into()));
                }
                acc.extend_from_slice(&s[next_pos..pos]);
                acc.extend_from_slice(&replacement);
                next_pos = pos + matched.len();
            }
            if acc.len() > vm.limits.max_string_len {
                return Err(vm.error("RangeError", "Invalid string length".into()));
            }
        }
        if next_pos < s.len() {
            acc.extend_from_slice(&s[next_pos..]);
        }
        vm.make_str(acc)
    })();
    vm.temp_roots.truncate(roots_base);
    r
}

/// RegExp.prototype[@@search] (22.2.6.12).
fn symbol_search(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    this_obj(vm, &t, "Symbol.search")?;
    let s = vm.to_string(&arg(a, 0))?;
    let prev = vm.get(&t, &key("lastIndex"))?;
    if !crate::props::same_value(&prev, &Value::Num(0.0)) {
        set_last_index(vm, &t, 0.0)?;
    }
    vm.temp_roots.push(prev.clone());
    let r = (|| {
        let res = regexp_exec(vm, &t, s)?;
        let cur = vm.get(&t, &key("lastIndex"))?;
        if !crate::props::same_value(&cur, &prev) {
            vm.set_strict(&t, key("lastIndex"), prev.clone())?;
        }
        if matches!(res, Value::Null) {
            return Ok(Value::Num(-1.0));
        }
        vm.get(&res, &key("index"))
    })();
    vm.temp_roots.pop();
    r
}

/// RegExp.prototype[@@split] (22.2.6.14).
fn symbol_split(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    this_obj(vm, &t, "Symbol.split")?;
    let s = vm.to_string(&arg(a, 0))?;
    let rc = regexp_ctor(vm);
    let c = species_constructor(vm, &t, rc)?;
    let fl = flags_string(vm, &t)?;
    let unicode = has_flag(&fl, 'u') || has_flag(&fl, 'v');
    let mut nf = fl.to_vec();
    if !has_flag(&fl, 'y') {
        nf.push(b'y' as u16);
    }
    let splitter = vm.construct(
        &c,
        &[t.clone(), Value::Str(nf.into())],
        "RegExp species constructor",
    )?;
    let arr = vm.new_array(vec![]);
    rooted(vm, &[splitter.clone(), Value::Obj(arr)], |vm| {
        let push = |vm: &mut Vm, v: Value| {
            if let Kind::Array(items) = &mut vm.heap.get_mut(arr).kind {
                items.push(v);
            }
        };
        let lim = match arg(a, 1) {
            Value::Undefined => u32::MAX,
            l => to_uint32(vm.to_number(&l)?),
        };
        if lim == 0 {
            return Ok(Value::Obj(arr));
        }
        if s.is_empty() {
            let z = regexp_exec(vm, &splitter, s.clone())?;
            if matches!(z, Value::Null) {
                push(vm, Value::Str(s.clone()));
            }
            return Ok(Value::Obj(arr));
        }
        let size = s.len();
        let (mut p, mut q) = (0usize, 0usize);
        let mut len_a = 0u32;
        while q < size {
            set_last_index(vm, &splitter, q as f64)?;
            let z = regexp_exec(vm, &splitter, s.clone())?;
            if matches!(z, Value::Null) {
                q = advance(&s, q, unicode);
                continue;
            }
            vm.temp_roots.push(z.clone());
            let e = last_index(vm, &splitter)?.min(size);
            if e == p {
                q = advance(&s, q, unicode);
                continue;
            }
            push(vm, Value::Str(s[p..q].to_vec().into()));
            len_a += 1;
            if len_a == lim {
                return Ok(Value::Obj(arr));
            }
            p = e;
            let Value::Obj(zo) = z else { unreachable!() };
            let n = crate::builtins_array::length_of(vm, zo)?;
            for i in 1..(n.max(1.0) as usize) {
                let c = vm.get(&Value::Obj(zo), &key(&i.to_string()))?;
                push(vm, c);
                len_a += 1;
                if len_a == lim {
                    return Ok(Value::Obj(arr));
                }
            }
            q = p;
        }
        push(vm, Value::Str(s[p..].to_vec().into()));
        Ok(Value::Obj(arr))
    })
}

// ---------- String.prototype methods ----------

fn install_string_methods(vm: &mut Vm) {
    let sp = vm.intr.string_proto;
    vm.define_native(
        sp,
        "match",
        |vm, t, a| {
            require_coercible(vm, &t, "match")?;
            let r = arg(a, 0);
            if matches!(r, Value::Obj(_)) {
                let k = PKey::Y(vm.wks.match_.clone());
                if let Some(m) = get_method(vm, &r, k)? {
                    return vm.call(&m, r, &[t]);
                }
            }
            let s = vm.to_string(&t)?;
            let rx = regexp_create(vm, r, Value::Undefined)?;
            rooted(vm, std::slice::from_ref(&rx), |vm| {
                let f = vm.get(&rx, &PKey::Y(vm.wks.match_.clone()))?;
                vm.call(&f, rx.clone(), &[Value::Str(s)])
            })
        },
        1,
    );
    vm.define_native(
        sp,
        "matchAll",
        |vm, t, a| {
            require_coercible(vm, &t, "matchAll")?;
            let r = arg(a, 0);
            if matches!(r, Value::Obj(_)) {
                if is_regexp(vm, &r)? {
                    let f = vm.get(&r, &key("flags"))?;
                    if matches!(f, Value::Undefined | Value::Null) {
                        return Err(type_error(
                            vm,
                            "String.prototype.matchAll: flags is null or undefined",
                        ));
                    }
                    let f = vm.to_string(&f)?;
                    if !has_flag(&f, 'g') {
                        return Err(type_error(
                            vm,
                            "String.prototype.matchAll called with a non-global RegExp argument",
                        ));
                    }
                }
                let k = PKey::Y(vm.wks.match_all.clone());
                if let Some(m) = get_method(vm, &r, k)? {
                    return vm.call(&m, r, &[t]);
                }
            }
            let s = vm.to_string(&t)?;
            let rx = regexp_create(vm, r, js("g"))?;
            rooted(vm, std::slice::from_ref(&rx), |vm| {
                let f = vm.get(&rx, &PKey::Y(vm.wks.match_all.clone()))?;
                vm.call(&f, rx.clone(), &[Value::Str(s)])
            })
        },
        1,
    );
    vm.define_native(
        sp,
        "search",
        |vm, t, a| {
            require_coercible(vm, &t, "search")?;
            let r = arg(a, 0);
            if matches!(r, Value::Obj(_)) {
                let k = PKey::Y(vm.wks.search.clone());
                if let Some(m) = get_method(vm, &r, k)? {
                    return vm.call(&m, r, &[t]);
                }
            }
            let s = vm.to_string(&t)?;
            let rx = regexp_create(vm, r, Value::Undefined)?;
            rooted(vm, std::slice::from_ref(&rx), |vm| {
                let f = vm.get(&rx, &PKey::Y(vm.wks.search.clone()))?;
                vm.call(&f, rx.clone(), &[Value::Str(s)])
            })
        },
        1,
    );
    vm.define_native(sp, "replace", |vm, t, a| string_replace(vm, t, a, false), 2);
    vm.define_native(
        sp,
        "replaceAll",
        |vm, t, a| string_replace(vm, t, a, true),
        2,
    );
    vm.define_native(
        sp,
        "split",
        |vm, t, a| {
            require_coercible(vm, &t, "split")?;
            let sep = arg(a, 0);
            if matches!(sep, Value::Obj(_)) {
                let k = PKey::Y(vm.wks.split.clone());
                if let Some(m) = get_method(vm, &sep, k)? {
                    return vm.call(&m, sep, &[t, arg(a, 1)]);
                }
            }
            let s = vm.to_string(&t)?;
            let lim = match arg(a, 1) {
                Value::Undefined => u32::MAX,
                l => to_uint32(vm.to_number(&l)?),
            };
            let r = vm.to_string(&sep)?;
            if lim == 0 {
                return Ok(Value::Obj(vm.new_array(vec![])));
            }
            if matches!(sep, Value::Undefined) {
                return Ok(Value::Obj(vm.new_array(vec![Value::Str(s)])));
            }
            if r.is_empty() {
                let items: Vec<Value> = s
                    .iter()
                    .take(lim as usize)
                    .map(|&u| Value::Str(vec![u].into()))
                    .collect();
                return Ok(Value::Obj(vm.new_array(items)));
            }
            if s.is_empty() {
                return Ok(Value::Obj(vm.new_array(vec![Value::Str(s)])));
            }
            let mut out = vec![];
            let mut i = 0;
            while let Some(j) = index_of(&s, &r, i) {
                out.push(Value::Str(s[i..j].to_vec().into()));
                if out.len() as u32 == lim {
                    return Ok(Value::Obj(vm.new_array(out)));
                }
                i = j + r.len();
            }
            out.push(Value::Str(s[i..].to_vec().into()));
            Ok(Value::Obj(vm.new_array(out)))
        },
        2,
    );
}

/// String.prototype.replace / replaceAll (22.1.3.19-20).
fn string_replace(vm: &mut Vm, t: Value, a: &[Value], all: bool) -> Result<Value, Abrupt> {
    let what = if all { "replaceAll" } else { "replace" };
    require_coercible(vm, &t, what)?;
    let sv = arg(a, 0);
    let rv = arg(a, 1);
    if matches!(sv, Value::Obj(_)) {
        if all && is_regexp(vm, &sv)? {
            let f = vm.get(&sv, &key("flags"))?;
            if matches!(f, Value::Undefined | Value::Null) {
                return Err(type_error(
                    vm,
                    "String.prototype.replaceAll: flags is null or undefined",
                ));
            }
            let f = vm.to_string(&f)?;
            if !has_flag(&f, 'g') {
                return Err(type_error(
                    vm,
                    "replaceAll must be called with a global RegExp",
                ));
            }
        }
        let k = PKey::Y(vm.wks.replace.clone());
        if let Some(m) = get_method(vm, &sv, k)? {
            return vm.call(&m, sv, &[t, rv]);
        }
    }
    let s = vm.to_string(&t)?;
    let search = vm.to_string(&sv)?;
    let functional = vm.is_callable(&rv);
    let tpl = if functional {
        Key::default()
    } else {
        vm.to_string(&rv)?
    };
    let mut positions = vec![];
    let advance_by = search.len().max(1);
    let mut p = index_of(&s, &search, 0);
    while let Some(i) = p {
        positions.push(i);
        if !all {
            break;
        }
        p = index_of(&s, &search, i + advance_by);
    }
    if positions.is_empty() {
        return Ok(Value::Str(s));
    }
    let mut out = vec![];
    let mut end_last = 0;
    for pos in positions {
        out.extend_from_slice(&s[end_last..pos]);
        let rep = if functional {
            let v = vm.call(
                &rv,
                Value::Undefined,
                &[
                    Value::Str(search.clone()),
                    Value::Num(pos as f64),
                    Value::Str(s.clone()),
                ],
            )?;
            vm.to_string(&v)?.to_vec()
        } else {
            get_substitution(vm, &search, &s, pos, &[], &Value::Undefined, &tpl)?
        };
        if out.len() + rep.len() > vm.limits.max_string_len {
            return Err(vm.error("RangeError", "Invalid string length".into()));
        }
        out.extend_from_slice(&rep);
        end_last = pos + search.len();
        if out.len() > vm.limits.max_string_len {
            return Err(vm.error("RangeError", "Invalid string length".into()));
        }
    }
    out.extend_from_slice(&s[end_last.min(s.len())..]);
    vm.make_str(out)
}

/// RegExp.escape (ECMA-262 22.2.5.1) over UTF-16 code units.
fn regexp_escape(s: &[u16]) -> Vec<u16> {
    fn push_str(out: &mut Vec<u16>, t: &str) {
        out.extend(t.encode_utf16());
    }
    let mut out: Vec<u16> = vec![];
    let mut i = 0;
    while i < s.len() {
        // Code point (lone surrogates stay single units).
        let u = s[i];
        let (c, n) = if (0xD800..0xDC00).contains(&u)
            && s.get(i + 1).is_some_and(|l| (0xDC00..0xE000).contains(l))
        {
            (
                0x10000 + ((u as u32 - 0xD800) << 10) + (s[i + 1] as u32 - 0xDC00),
                2,
            )
        } else {
            (u as u32, 1)
        };
        let ch = char::from_u32(c);
        if out.is_empty() && ch.is_some_and(|x| x.is_ascii_alphanumeric()) {
            push_str(&mut out, &format!("\\x{c:02x}"));
        } else if ch.is_some_and(|x| "^$\\.*+?()[]{}|/".contains(x)) {
            out.push('\\' as u16);
            out.push(c as u16);
        } else if let Some(e) = match c {
            9 => Some('t'),
            10 => Some('n'),
            11 => Some('v'),
            12 => Some('f'),
            13 => Some('r'),
            _ => None,
        } {
            out.push('\\' as u16);
            out.push(e as u16);
        } else {
            let other = ch.is_some_and(|x| ",-=<>#&!%:;@~'`\"".contains(x));
            let white = matches!(c, 0x9 | 0xB | 0xC | 0xFEFF | 0xA | 0xD | 0x2028 | 0x2029)
                || ch.is_some_and(aeris_unicode::is_space_separator);
            let surrogate = (0xD800..0xE000).contains(&c);
            if other || white || surrogate {
                if c <= 0xFF {
                    push_str(&mut out, &format!("\\x{c:02x}"));
                } else {
                    for &cu in &s[i..i + n] {
                        push_str(&mut out, &format!("\\u{cu:04x}"));
                    }
                }
            } else {
                out.extend_from_slice(&s[i..i + n]);
            }
        }
        i += n;
    }
    out
}
