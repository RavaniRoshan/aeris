//! Keyed collections (ECMA-262 24.1-24.4): Map, Set (including the ES2025 set methods),
//! WeakMap, WeakSet; WeakRef and FinalizationRegistry (26.1-26.2); Map.groupBy and
//! Object.groupBy (24.1.2.1, 20.1.2.11).
//!
//! Map/Set keep insertion order in an entry vector with tombstones so live iterators keep
//! their position (iteration visits entries added later and skips deleted ones). Weak
//! collections are traced as ephemerons by the collector (see `Vm::collect_garbage`).
use crate::builtins_array::{
    get_iterator, iterator_close_on_error, iterator_step_value, rooted, IterRecord,
};
use crate::vm::*;
use std::collections::HashMap;

fn arg(a: &[Value], i: usize) -> Value {
    a.get(i).cloned().unwrap_or(Value::Undefined)
}

fn type_error(vm: &mut Vm, m: &str) -> Abrupt {
    vm.error("TypeError", m.into())
}

/// SameValueZero identity of a value, usable as a hash key.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum MapKey {
    Undef,
    Null,
    Bool(bool),
    Num(u64),
    Str(Key),
    Sym(usize),
    Obj(ObjRef),
    Big(crate::bigint::BigInt),
}

pub fn map_key(v: &Value) -> MapKey {
    match v {
        Value::Undefined | Value::Empty => MapKey::Undef,
        Value::Null => MapKey::Null,
        Value::Bool(b) => MapKey::Bool(*b),
        Value::Num(n) => {
            let n = if n.is_nan() {
                f64::NAN
            } else if *n == 0.0 {
                0.0
            } else {
                *n
            };
            MapKey::Num(n.to_bits())
        }
        Value::Str(s) => MapKey::Str(s.clone()),
        Value::Sym(s) => MapKey::Sym(std::rc::Rc::as_ptr(&s.0) as usize),
        Value::Obj(o) => MapKey::Obj(*o),
        Value::Big(b) => MapKey::Big((**b).clone()),
    }
}

#[derive(Default)]
pub struct MapData {
    pub entries: Vec<Option<(Value, Value)>>,
    pub index: HashMap<MapKey, usize>,
    pub size: usize,
    /// Iterators over this collection (weak; fixed up when tombstones are compacted).
    pub iters: Vec<ObjRef>,
}

impl MapData {
    pub fn get(&self, k: &Value) -> Option<&Value> {
        self.index
            .get(&map_key(k))
            .and_then(|&i| self.entries[i].as_ref().map(|(_, v)| v))
    }
    pub fn has(&self, k: &Value) -> bool {
        self.index.contains_key(&map_key(k))
    }
    pub fn set(&mut self, k: Value, v: Value) {
        let k = match k {
            Value::Num(n) if n.to_bits() == (-0.0f64).to_bits() => Value::Num(0.0),
            k => k,
        };
        match self.index.get(&map_key(&k)) {
            Some(&i) => self.entries[i] = Some((k, v)),
            None => {
                self.index.insert(map_key(&k), self.entries.len());
                self.entries.push(Some((k, v)));
                self.size += 1;
            }
        }
    }
    pub fn delete(&mut self, k: &Value) -> bool {
        match self.index.remove(&map_key(k)) {
            Some(i) => {
                self.entries[i] = None;
                self.size -= 1;
                true
            }
            None => false,
        }
    }
    pub fn clear(&mut self) {
        for e in self.entries.iter_mut() {
            *e = None;
        }
        self.index.clear();
        self.size = 0;
    }
}

/// Weak collection data: object keys (weak) and symbol keys (held strongly; symbols are not
/// collected by this engine, so this is unobservable).
#[derive(Default)]
pub struct WeakData {
    pub objs: HashMap<ObjRef, Value>,
    pub syms: Vec<(Sym, Value)>,
}

pub struct FinRegData {
    pub cleanup: Value,
    /// (target weak, held value strong, unregister token weak)
    pub cells: Vec<(WeakTarget, Value, Option<WeakTarget>)>,
}

#[derive(Clone, Debug)]
pub enum WeakTarget {
    Obj(ObjRef),
    Sym(Sym),
}

impl WeakTarget {
    pub fn same(&self, v: &Value) -> bool {
        match (self, v) {
            (WeakTarget::Obj(a), Value::Obj(b)) => a == b,
            (WeakTarget::Sym(a), Value::Sym(b)) => std::rc::Rc::ptr_eq(&a.0, &b.0),
            _ => false,
        }
    }
    pub fn value(&self) -> Value {
        match self {
            WeakTarget::Obj(o) => Value::Obj(*o),
            WeakTarget::Sym(s) => Value::Sym(s.clone()),
        }
    }
}

/// CanBeHeldWeakly (9.13): objects and non-registered symbols.
fn can_be_held_weakly(v: &Value) -> Option<WeakTarget> {
    match v {
        Value::Obj(o) => Some(WeakTarget::Obj(*o)),
        Value::Sym(s) if !s.0.registered => Some(WeakTarget::Sym(s.clone())),
        _ => None,
    }
}

fn map_data<'a>(
    vm: &'a mut Vm,
    t: &Value,
    set: bool,
    what: &str,
) -> Result<&'a mut MapData, Abrupt> {
    let ok = matches!(t, Value::Obj(o) if matches!(&vm.heap.get(*o).kind, Kind::Coll(_, s) if *s == set));
    if !ok {
        let ty = if set { "Set" } else { "Map" };
        return Err(type_error(
            vm,
            &format!("Method {ty}.prototype.{what} called on incompatible receiver"),
        ));
    }
    let Value::Obj(o) = t else { unreachable!() };
    match &mut vm.heap.get_mut(*o).kind {
        Kind::Coll(d, _) => Ok(d),
        _ => unreachable!(),
    }
}

fn weak_data<'a>(
    vm: &'a mut Vm,
    t: &Value,
    set: bool,
    what: &str,
) -> Result<&'a mut WeakData, Abrupt> {
    let ok = matches!(t, Value::Obj(o) if matches!(&vm.heap.get(*o).kind, Kind::WeakColl(_, s) if *s == set));
    if !ok {
        let ty = if set { "WeakSet" } else { "WeakMap" };
        return Err(type_error(
            vm,
            &format!("Method {ty}.prototype.{what} called on incompatible receiver"),
        ));
    }
    let Value::Obj(o) = t else { unreachable!() };
    match &mut vm.heap.get_mut(*o).kind {
        Kind::WeakColl(d, _) => Ok(d),
        _ => unreachable!(),
    }
}

/// Compact tombstones when they dominate, fixing up live iterator positions.
fn maybe_compact(vm: &mut Vm, o: ObjRef) {
    let (dead, total) = match &vm.heap.get(o).kind {
        Kind::Coll(d, _) => (d.entries.len() - d.size, d.entries.len()),
        _ => return,
    };
    if dead < 64 || dead * 2 < total {
        return;
    }
    let Kind::Coll(d, _) = &mut vm.heap.get_mut(o).kind else {
        return;
    };
    let mut remap = vec![0usize; d.entries.len() + 1];
    let mut out = Vec::with_capacity(d.size);
    for (i, e) in d.entries.drain(..).enumerate() {
        remap[i] = out.len();
        if let Some(e) = e {
            out.push(Some(e));
        }
    }
    remap[total] = out.len();
    d.entries = out;
    d.index.clear();
    for (i, e) in d.entries.iter().enumerate() {
        if let Some((k, _)) = e {
            d.index.insert(map_key(k), i);
        }
    }
    let iters = std::mem::take(&mut d.iters);
    let mut keep = vec![];
    for it in iters {
        if !vm.heap.is_live(it) {
            continue;
        }
        if let Kind::CollIter { pos, .. } = &mut vm.heap.get_mut(it).kind {
            *pos = remap[(*pos).min(total)];
            keep.push(it);
        }
    }
    if let Kind::Coll(d, _) = &mut vm.heap.get_mut(o).kind {
        d.iters = keep;
    }
}

fn new_coll(vm: &mut Vm, t: Value, set: bool) -> ObjRef {
    let Value::Obj(o) = t else { unreachable!() };
    vm.heap.get_mut(o).kind = Kind::Coll(Box::default(), set);
    o
}

/// Shared constructor body: `new Map(iterable)` / `new Set(iterable)` via the adder method.
fn coll_ctor(vm: &mut Vm, t: Value, a: &[Value], set: bool, weak: bool) -> Result<Value, Abrupt> {
    let name = match (set, weak) {
        (false, false) => "Map",
        (true, false) => "Set",
        (false, true) => "WeakMap",
        (true, true) => "WeakSet",
    };
    if !vm.constructing {
        return Err(type_error(
            vm,
            &format!("Constructor {name} requires 'new'"),
        ));
    }
    let o = if weak {
        let Value::Obj(o) = t else { unreachable!() };
        vm.heap.get_mut(o).kind = Kind::WeakColl(Box::default(), set);
        o
    } else {
        new_coll(vm, t, set)
    };
    let iterable = arg(a, 0);
    if matches!(iterable, Value::Undefined | Value::Null) {
        return Ok(Value::Obj(o));
    }
    rooted(vm, &[Value::Obj(o), iterable.clone()], |vm| {
        let adder = vm.get(&Value::Obj(o), &key(if set { "add" } else { "set" }))?;
        if !vm.is_callable(&adder) {
            return Err(type_error(vm, &format!("{name} adder is not callable")));
        }
        vm.temp_roots.push(adder.clone());
        let rec = get_iterator(vm, &iterable)?;
        vm.temp_roots.push(rec.iterator.clone());
        vm.temp_roots.push(rec.next.clone());
        while let Some(item) = iterator_step_value(vm, &rec)? {
            vm.temp_roots.push(item.clone());
            let r = (|| {
                if set {
                    vm.call(&adder, Value::Obj(o), &[item])?;
                } else {
                    if !matches!(item, Value::Obj(_)) {
                        return Err(type_error(vm, "Iterator value is not an entry object"));
                    }
                    let k = vm.get(&item, &key("0"))?;
                    vm.temp_roots.push(k.clone());
                    let v = vm.get(&item, &key("1"))?;
                    vm.call(&adder, Value::Obj(o), &[k, v])?;
                }
                Ok(())
            })();
            if let Err(e) = r {
                return Err(iterator_close_on_error(vm, &rec, e));
            }
            vm.temp_roots.pop();
        }
        Ok(Value::Obj(o))
    })
}

fn coll_iter(vm: &mut Vm, t: &Value, set: bool, mode: u8, what: &str) -> Result<Value, Abrupt> {
    map_data(vm, t, set, what)?;
    let Value::Obj(o) = t else { unreachable!() };
    let proto = if set {
        vm.set_iter_proto
    } else {
        vm.map_iter_proto
    };
    let it = vm.alloc(
        proto,
        Kind::CollIter {
            coll: *o,
            pos: 0,
            mode,
            done: false,
        },
    );
    if let Kind::Coll(d, _) = &mut vm.heap.get_mut(*o).kind {
        d.iters.push(it);
    }
    Ok(Value::Obj(it))
}

fn coll_iter_next(vm: &mut Vm, t: Value, set: bool) -> Result<Value, Abrupt> {
    let it = match &t {
        Value::Obj(o) if matches!(&vm.heap.get(*o).kind, Kind::CollIter { coll, .. } if matches!(&vm.heap.get(*coll).kind, Kind::Coll(_, s) if *s == set)) => {
            *o
        }
        _ => {
            return Err(type_error(
                vm,
                "next method called on incompatible receiver",
            ))
        }
    };
    let (coll, mut pos, mode, done) = match &vm.heap.get(it).kind {
        Kind::CollIter {
            coll,
            pos,
            mode,
            done,
        } => (*coll, *pos, *mode, *done),
        _ => unreachable!(),
    };
    if done {
        return Ok(crate::builtins_array::iter_result(
            vm,
            Value::Undefined,
            true,
        ));
    }
    let found = match &vm.heap.get(coll).kind {
        Kind::Coll(d, _) => loop {
            match d.entries.get(pos) {
                None => break None,
                Some(None) => pos += 1,
                Some(Some((k, v))) => {
                    pos += 1;
                    break Some((k.clone(), v.clone()));
                }
            }
        },
        _ => unreachable!(),
    };
    if let Kind::CollIter {
        pos: p, done: d, ..
    } = &mut vm.heap.get_mut(it).kind
    {
        *p = pos;
        *d = found.is_none();
    }
    let Some((k, v)) = found else {
        return Ok(crate::builtins_array::iter_result(
            vm,
            Value::Undefined,
            true,
        ));
    };
    let value = match mode {
        0 => k,
        1 => v,
        _ => Value::Obj(vm.new_array(vec![k, v])),
    };
    Ok(crate::builtins_array::iter_result(vm, value, false))
}

fn ctor_with_proto(vm: &mut Vm, name: &'static str, f: NativeFn, arity: u32) -> (ObjRef, ObjRef) {
    let op = vm.intr.object_proto;
    let proto = vm.alloc(Some(op), Kind::Ordinary);
    let c = vm.native(name, f, arity, true);
    vm.heap
        .get_mut(c)
        .props
        .define(key("prototype"), Value::Obj(proto), 0);
    vm.heap
        .get_mut(proto)
        .props
        .define(key("constructor"), Value::Obj(c), HIDDEN);
    let tag = PKey::Y(vm.wks.to_string_tag.clone());
    vm.heap
        .get_mut(proto)
        .props
        .define(tag, js(name), CONFIGURABLE);
    let g = vm.global;
    vm.heap
        .get_mut(g)
        .props
        .define(key(name), Value::Obj(c), HIDDEN);
    vm.host_roots.push(proto);
    (c, proto)
}

fn species_getter(vm: &mut Vm, c: ObjRef) {
    let sp = vm.native("get [Symbol.species]", |_, t, _| Ok(t), 0, false);
    let k = PKey::Y(vm.wks.species.clone());
    vm.define_accessor(c, k, Value::Obj(sp), true, CONFIGURABLE);
}

fn iter_proto(vm: &mut Vm, tag: &str, next: NativeFn) -> ObjRef {
    let ip = vm.intr.iterator_proto;
    let p = vm.alloc(Some(ip), Kind::Ordinary);
    vm.host_roots.push(p);
    vm.define_native(p, "next", next, 0);
    let k = PKey::Y(vm.wks.to_string_tag.clone());
    vm.heap.get_mut(p).props.define(k, js(tag), CONFIGURABLE);
    p
}

fn for_each(vm: &mut Vm, t: Value, a: &[Value], set: bool) -> Result<Value, Abrupt> {
    map_data(vm, &t, set, "forEach")?;
    let cb = arg(a, 0);
    if !vm.is_callable(&cb) {
        return Err(type_error(vm, "forEach callback is not a function"));
    }
    let Value::Obj(o) = t else { unreachable!() };
    let it = vm.alloc(
        None,
        Kind::CollIter {
            coll: o,
            pos: 0,
            mode: 2,
            done: false,
        },
    );
    if let Kind::Coll(d, _) = &mut vm.heap.get_mut(o).kind {
        d.iters.push(it);
    }
    rooted(vm, &[Value::Obj(it), cb.clone(), t.clone()], |vm| loop {
        let (mut pos, _) = match &vm.heap.get(it).kind {
            Kind::CollIter { pos, .. } => (*pos, ()),
            _ => unreachable!(),
        };
        let found = match &vm.heap.get(o).kind {
            Kind::Coll(d, _) => loop {
                match d.entries.get(pos) {
                    None => break None,
                    Some(None) => pos += 1,
                    Some(Some((k, v))) => {
                        pos += 1;
                        break Some((k.clone(), v.clone()));
                    }
                }
            },
            _ => unreachable!(),
        };
        if let Kind::CollIter { pos: p, .. } = &mut vm.heap.get_mut(it).kind {
            *p = pos;
        }
        let Some((k, v)) = found else {
            return Ok(Value::Undefined);
        };
        let args = if set {
            [k.clone(), k, t.clone()]
        } else {
            [v, k, t.clone()]
        };
        vm.call(&cb, arg(a, 1), &args)?;
    })
}

/// Set record for the ES2025 set methods (GetSetRecord, 24.2.1.2).
struct SetRec {
    set: Value,
    size: f64,
    has: Value,
    keys: Value,
}

fn get_set_record(vm: &mut Vm, o: &Value) -> Result<SetRec, Abrupt> {
    if !matches!(o, Value::Obj(_)) {
        return Err(type_error(vm, "set operation argument is not an object"));
    }
    let raw = vm.get(o, &key("size"))?;
    let num = vm.to_number(&raw)?;
    if num.is_nan() {
        return Err(type_error(vm, "set-like size is NaN"));
    }
    let size = crate::builtins_array::to_integer_or_infinity(vm, &Value::Num(num))?;
    if size < 0.0 {
        return Err(vm.error("RangeError", "set-like size is negative".into()));
    }
    let has = vm.get(o, &key("has"))?;
    if !vm.is_callable(&has) {
        return Err(type_error(vm, "set-like 'has' is not callable"));
    }
    let keys = vm.get(o, &key("keys"))?;
    if !vm.is_callable(&keys) {
        return Err(type_error(vm, "set-like 'keys' is not callable"));
    }
    Ok(SetRec {
        set: o.clone(),
        size,
        has,
        keys,
    })
}

fn keys_iter(vm: &mut Vm, r: &SetRec) -> Result<IterRecord, Abrupt> {
    let it = vm.call(&r.keys, r.set.clone(), &[])?;
    if !matches!(it, Value::Obj(_)) {
        return Err(type_error(vm, "set-like keys() did not return an object"));
    }
    let next = vm.get(&it, &key("next"))?;
    Ok(IterRecord { iterator: it, next })
}

fn set_elems(vm: &Vm, o: ObjRef) -> Vec<Value> {
    match &vm.heap.get(o).kind {
        Kind::Coll(d, _) => d.entries.iter().flatten().map(|(k, _)| k.clone()).collect(),
        _ => vec![],
    }
}

fn set_has(vm: &Vm, o: ObjRef, v: &Value) -> bool {
    matches!(&vm.heap.get(o).kind, Kind::Coll(d, _) if d.has(v))
}

fn canon_zero(v: Value) -> Value {
    match v {
        Value::Num(n) if n.to_bits() == (-0.0f64).to_bits() => Value::Num(0.0),
        v => v,
    }
}

fn new_set_from(vm: &mut Vm, items: Vec<Value>) -> Value {
    let proto = vm.set_proto;
    let o = vm.alloc(proto, Kind::Coll(Box::default(), true));
    if let Kind::Coll(d, _) = &mut vm.heap.get_mut(o).kind {
        for v in items {
            d.set(v, Value::Undefined);
        }
    }
    Value::Obj(o)
}

fn set_op(vm: &mut Vm, t: Value, a: &[Value], op: &str) -> Result<Value, Abrupt> {
    map_data(vm, &t, true, op)?;
    let Value::Obj(o) = t else { unreachable!() };
    let rec = get_set_record(vm, &arg(a, 0))?;
    let roots = [
        t.clone(),
        rec.set.clone(),
        rec.has.clone(),
        rec.keys.clone(),
    ];
    rooted(vm, &roots, |vm| {
        let this_size = match &vm.heap.get(o).kind {
            Kind::Coll(d, _) => d.size as f64,
            _ => 0.0,
        };
        let iterate_other = |vm: &mut Vm,
                             f: &mut dyn FnMut(&mut Vm, Value) -> Result<bool, Abrupt>|
         -> Result<bool, Abrupt> {
            let it = keys_iter(vm, &rec)?;
            vm.temp_roots.push(it.iterator.clone());
            vm.temp_roots.push(it.next.clone());
            while let Some(v) = iterator_step_value(vm, &it)? {
                let v = canon_zero(v);
                vm.temp_roots.push(v.clone());
                match f(vm, v) {
                    Ok(true) => {}
                    Ok(false) => {
                        crate::builtins_array::iterator_close(vm, &it)?;
                        return Ok(false);
                    }
                    Err(e) => return Err(e),
                }
            }
            Ok(true)
        };
        // Live iteration over this set's entries (entries may change during calls).
        let each_this = |vm: &mut Vm,
                         f: &mut dyn FnMut(&mut Vm, Value) -> Result<bool, Abrupt>|
         -> Result<bool, Abrupt> {
            let mut i = 0;
            loop {
                let e = match &vm.heap.get(o).kind {
                    Kind::Coll(d, _) => match d.entries.get(i) {
                        None => return Ok(true),
                        Some(e) => e.clone(),
                    },
                    _ => return Ok(true),
                };
                i += 1;
                if let Some((k, _)) = e {
                    vm.temp_roots.push(k.clone());
                    if !f(vm, k)? {
                        return Ok(false);
                    }
                }
            }
        };
        let call_has = |vm: &mut Vm, v: Value| -> Result<bool, Abrupt> {
            let r = vm.call(&rec.has, rec.set.clone(), &[v])?;
            Ok(vm.truthy(&r))
        };
        match op {
            "union" => {
                let mut result = set_elems(vm, o);
                let r = new_set_from(vm, std::mem::take(&mut result));
                vm.temp_roots.push(r.clone());
                let Value::Obj(ro) = r else { unreachable!() };
                iterate_other(vm, &mut |vm, v| {
                    if let Kind::Coll(d, _) = &mut vm.heap.get_mut(ro).kind {
                        if !d.has(&v) {
                            d.set(v, Value::Undefined);
                        }
                    }
                    Ok(true)
                })?;
                Ok(r)
            }
            "intersection" => {
                let r = new_set_from(vm, vec![]);
                vm.temp_roots.push(r.clone());
                let Value::Obj(ro) = r else { unreachable!() };
                let add = |vm: &mut Vm, v: Value| {
                    if let Kind::Coll(d, _) = &mut vm.heap.get_mut(ro).kind {
                        if !d.has(&v) {
                            d.set(v, Value::Undefined);
                        }
                    }
                };
                if this_size <= rec.size {
                    each_this(vm, &mut |vm, e| {
                        if call_has(vm, e.clone())? {
                            add(vm, e);
                        }
                        Ok(true)
                    })?;
                } else {
                    iterate_other(vm, &mut |vm, v| {
                        if set_has(vm, o, &v) {
                            add(vm, v);
                        }
                        Ok(true)
                    })?;
                }
                Ok(r)
            }
            "difference" => {
                let r = new_set_from(vm, set_elems(vm, o));
                vm.temp_roots.push(r.clone());
                let Value::Obj(ro) = r else { unreachable!() };
                let remove = |vm: &mut Vm, v: &Value| {
                    if let Kind::Coll(d, _) = &mut vm.heap.get_mut(ro).kind {
                        d.delete(v);
                    }
                };
                if this_size <= rec.size {
                    for e in set_elems(vm, o) {
                        if !set_has(vm, ro, &e) {
                            continue;
                        }
                        vm.temp_roots.push(e.clone());
                        if call_has(vm, e.clone())? {
                            remove(vm, &e);
                        }
                    }
                } else {
                    iterate_other(vm, &mut |vm, v| {
                        remove(vm, &v);
                        Ok(true)
                    })?;
                }
                Ok(r)
            }
            "symmetricDifference" => {
                let r = new_set_from(vm, set_elems(vm, o));
                vm.temp_roots.push(r.clone());
                let Value::Obj(ro) = r else { unreachable!() };
                iterate_other(vm, &mut |vm, v| {
                    let in_this = set_has(vm, o, &v);
                    if let Kind::Coll(d, _) = &mut vm.heap.get_mut(ro).kind {
                        if in_this {
                            d.delete(&v);
                        } else if !d.has(&v) {
                            d.set(v, Value::Undefined);
                        }
                    }
                    Ok(true)
                })?;
                Ok(r)
            }
            "isSubsetOf" => {
                if this_size > rec.size {
                    return Ok(Value::Bool(false));
                }
                let ok = each_this(vm, &mut |vm, e| call_has(vm, e))?;
                Ok(Value::Bool(ok))
            }
            "isSupersetOf" => {
                if this_size < rec.size {
                    return Ok(Value::Bool(false));
                }
                let ok = iterate_other(vm, &mut |vm, v| Ok(set_has(vm, o, &v)))?;
                Ok(Value::Bool(ok))
            }
            _ => {
                // isDisjointFrom
                let ok = if this_size <= rec.size {
                    each_this(vm, &mut |vm, e| Ok(!call_has(vm, e)?))?
                } else {
                    iterate_other(vm, &mut |vm, v| Ok(!set_has(vm, o, &v)))?
                };
                Ok(Value::Bool(ok))
            }
        }
    })
}

/// GroupBy (7.3.35): (key, values) in first-seen order.
fn group_by(
    vm: &mut Vm,
    items: &Value,
    cb: &Value,
    property_keys: bool,
) -> Result<Vec<(Value, Vec<Value>)>, Abrupt> {
    if matches!(items, Value::Undefined | Value::Null) {
        return Err(type_error(vm, "groupBy called on null or undefined"));
    }
    if !vm.is_callable(cb) {
        return Err(type_error(vm, "groupBy callback is not a function"));
    }
    let rec = get_iterator(vm, items)?;
    let base = vm.temp_roots.len();
    vm.temp_roots.push(rec.iterator.clone());
    vm.temp_roots.push(rec.next.clone());
    let r = (|| {
        let mut groups: Vec<(Value, Vec<Value>)> = vec![];
        let mut k = 0f64;
        while let Some(v) = iterator_step_value(vm, &rec)? {
            vm.temp_roots.push(v.clone());
            let key_v = match vm.call(cb, Value::Undefined, &[v.clone(), Value::Num(k)]) {
                Ok(kv) => kv,
                Err(e) => return Err(iterator_close_on_error(vm, &rec, e)),
            };
            let key_v = if property_keys {
                match vm.to_key(&key_v) {
                    Ok(pk) => pk.to_value(),
                    Err(e) => return Err(iterator_close_on_error(vm, &rec, e)),
                }
            } else {
                canon_zero(key_v)
            };
            vm.temp_roots.push(key_v.clone());
            let mk = map_key(&key_v);
            match groups.iter_mut().find(|(g, _)| map_key(g) == mk) {
                Some((_, list)) => list.push(v),
                None => groups.push((key_v, vec![v])),
            }
            k += 1.0;
        }
        Ok(groups)
    })();
    vm.temp_roots.truncate(base);
    r
}

pub fn install(vm: &mut Vm) {
    // ----- Map -----
    let (mc, mp) = ctor_with_proto(vm, "Map", |vm, t, a| coll_ctor(vm, t, a, false, false), 0);
    vm.map_proto = Some(mp);
    species_getter(vm, mc);
    vm.define_native(
        mp,
        "get",
        |vm, t, a| {
            Ok(map_data(vm, &t, false, "get")?
                .get(&arg(a, 0))
                .cloned()
                .unwrap_or(Value::Undefined))
        },
        1,
    );
    vm.define_native(
        mp,
        "set",
        |vm, t, a| {
            map_data(vm, &t, false, "set")?.set(arg(a, 0), arg(a, 1));
            Ok(t)
        },
        2,
    );
    vm.define_native(
        mp,
        "has",
        |vm, t, a| Ok(Value::Bool(map_data(vm, &t, false, "has")?.has(&arg(a, 0)))),
        1,
    );
    vm.define_native(
        mp,
        "delete",
        |vm, t, a| {
            let r = map_data(vm, &t, false, "delete")?.delete(&arg(a, 0));
            if let Value::Obj(o) = t {
                maybe_compact(vm, o);
            }
            Ok(Value::Bool(r))
        },
        1,
    );
    vm.define_native(
        mp,
        "clear",
        |vm, t, _| {
            map_data(vm, &t, false, "clear")?.clear();
            Ok(Value::Undefined)
        },
        0,
    );
    vm.define_native(mp, "forEach", |vm, t, a| for_each(vm, t, a, false), 1);
    vm.define_native(
        mp,
        "keys",
        |vm, t, _| coll_iter(vm, &t, false, 0, "keys"),
        0,
    );
    vm.define_native(
        mp,
        "values",
        |vm, t, _| coll_iter(vm, &t, false, 1, "values"),
        0,
    );
    let entries = vm.define_native(
        mp,
        "entries",
        |vm, t, _| coll_iter(vm, &t, false, 2, "entries"),
        0,
    );
    let k = PKey::Y(vm.wks.iterator.clone());
    vm.heap
        .get_mut(mp)
        .props
        .define(k, Value::Obj(entries), HIDDEN);
    let sz = vm.native(
        "get size",
        |vm, t, _| Ok(Value::Num(map_data(vm, &t, false, "size")?.size as f64)),
        0,
        false,
    );
    vm.define_accessor(mp, key("size"), Value::Obj(sz), true, CONFIGURABLE);
    vm.define_native(
        mc,
        "groupBy",
        |vm, _, a| {
            let groups = group_by(vm, &arg(a, 0), &arg(a, 1), false)?;
            let proto = vm.map_proto;
            let m = vm.alloc(proto, Kind::Coll(Box::default(), false));
            for (k, list) in groups {
                let arr = vm.new_array(list);
                if let Kind::Coll(d, _) = &mut vm.heap.get_mut(m).kind {
                    d.set(k, Value::Obj(arr));
                }
            }
            Ok(Value::Obj(m))
        },
        2,
    );
    let mip = iter_proto(vm, "Map Iterator", |vm, t, _| coll_iter_next(vm, t, false));
    vm.map_iter_proto = Some(mip);

    // ----- Set -----
    let (sc, sp) = ctor_with_proto(vm, "Set", |vm, t, a| coll_ctor(vm, t, a, true, false), 0);
    vm.set_proto = Some(sp);
    species_getter(vm, sc);
    vm.define_native(
        sp,
        "add",
        |vm, t, a| {
            let d = map_data(vm, &t, true, "add")?;
            let v = arg(a, 0);
            if !d.has(&v) {
                d.set(v, Value::Undefined);
            }
            Ok(t)
        },
        1,
    );
    vm.define_native(
        sp,
        "has",
        |vm, t, a| Ok(Value::Bool(map_data(vm, &t, true, "has")?.has(&arg(a, 0)))),
        1,
    );
    vm.define_native(
        sp,
        "delete",
        |vm, t, a| {
            let r = map_data(vm, &t, true, "delete")?.delete(&arg(a, 0));
            if let Value::Obj(o) = t {
                maybe_compact(vm, o);
            }
            Ok(Value::Bool(r))
        },
        1,
    );
    vm.define_native(
        sp,
        "clear",
        |vm, t, _| {
            map_data(vm, &t, true, "clear")?.clear();
            Ok(Value::Undefined)
        },
        0,
    );
    vm.define_native(sp, "forEach", |vm, t, a| for_each(vm, t, a, true), 1);
    vm.define_native(
        sp,
        "entries",
        |vm, t, _| coll_iter(vm, &t, true, 2, "entries"),
        0,
    );
    let values = vm.define_native(
        sp,
        "values",
        |vm, t, _| coll_iter(vm, &t, true, 0, "values"),
        0,
    );
    vm.heap
        .get_mut(sp)
        .props
        .define(key("keys"), Value::Obj(values), HIDDEN);
    let k = PKey::Y(vm.wks.iterator.clone());
    vm.heap
        .get_mut(sp)
        .props
        .define(k, Value::Obj(values), HIDDEN);
    let sz = vm.native(
        "get size",
        |vm, t, _| Ok(Value::Num(map_data(vm, &t, true, "size")?.size as f64)),
        0,
        false,
    );
    vm.define_accessor(sp, key("size"), Value::Obj(sz), true, CONFIGURABLE);
    let ops: [(&'static str, NativeFn); 7] = [
        ("union", |vm, t, a| set_op(vm, t, a, "union")),
        ("intersection", |vm, t, a| set_op(vm, t, a, "intersection")),
        ("difference", |vm, t, a| set_op(vm, t, a, "difference")),
        ("symmetricDifference", |vm, t, a| {
            set_op(vm, t, a, "symmetricDifference")
        }),
        ("isSubsetOf", |vm, t, a| set_op(vm, t, a, "isSubsetOf")),
        ("isSupersetOf", |vm, t, a| set_op(vm, t, a, "isSupersetOf")),
        ("isDisjointFrom", |vm, t, a| {
            set_op(vm, t, a, "isDisjointFrom")
        }),
    ];
    for (n, f) in ops {
        vm.define_native(sp, n, f, 1);
    }
    let sip = iter_proto(vm, "Set Iterator", |vm, t, _| coll_iter_next(vm, t, true));
    vm.set_iter_proto = Some(sip);

    // ----- WeakMap / WeakSet -----
    let (_, wmp) = ctor_with_proto(
        vm,
        "WeakMap",
        |vm, t, a| coll_ctor(vm, t, a, false, true),
        0,
    );
    vm.define_native(
        wmp,
        "get",
        |vm, t, a| {
            let k = arg(a, 0);
            let d = weak_data(vm, &t, false, "get")?;
            Ok(match &k {
                Value::Obj(o) => d.objs.get(o).cloned(),
                Value::Sym(s) => d
                    .syms
                    .iter()
                    .find(|(x, _)| std::rc::Rc::ptr_eq(&x.0, &s.0))
                    .map(|(_, v)| v.clone()),
                _ => None,
            }
            .unwrap_or(Value::Undefined))
        },
        1,
    );
    vm.define_native(
        wmp,
        "set",
        |vm, t, a| {
            let k = arg(a, 0);
            weak_data(vm, &t, false, "set")?;
            let Some(w) = can_be_held_weakly(&k) else {
                return Err(type_error(vm, "Invalid value used as weak map key"));
            };
            let d = weak_data(vm, &t, false, "set")?;
            weak_insert(d, w, arg(a, 1));
            Ok(t)
        },
        2,
    );
    vm.define_native(
        wmp,
        "has",
        |vm, t, a| {
            Ok(Value::Bool(weak_has(
                weak_data(vm, &t, false, "has")?,
                &arg(a, 0),
            )))
        },
        1,
    );
    vm.define_native(
        wmp,
        "delete",
        |vm, t, a| {
            Ok(Value::Bool(weak_delete(
                weak_data(vm, &t, false, "delete")?,
                &arg(a, 0),
            )))
        },
        1,
    );
    let (_, wsp) = ctor_with_proto(vm, "WeakSet", |vm, t, a| coll_ctor(vm, t, a, true, true), 0);
    vm.define_native(
        wsp,
        "add",
        |vm, t, a| {
            let k = arg(a, 0);
            weak_data(vm, &t, true, "add")?;
            let Some(w) = can_be_held_weakly(&k) else {
                return Err(type_error(vm, "Invalid value used in weak set"));
            };
            let d = weak_data(vm, &t, true, "add")?;
            weak_insert(d, w, Value::Undefined);
            Ok(t)
        },
        1,
    );
    vm.define_native(
        wsp,
        "has",
        |vm, t, a| {
            Ok(Value::Bool(weak_has(
                weak_data(vm, &t, true, "has")?,
                &arg(a, 0),
            )))
        },
        1,
    );
    vm.define_native(
        wsp,
        "delete",
        |vm, t, a| {
            Ok(Value::Bool(weak_delete(
                weak_data(vm, &t, true, "delete")?,
                &arg(a, 0),
            )))
        },
        1,
    );

    // ----- WeakRef -----
    let (_, wrp) = ctor_with_proto(
        vm,
        "WeakRef",
        |vm, t, a| {
            if !vm.constructing {
                return Err(type_error(vm, "Constructor WeakRef requires 'new'"));
            }
            let Some(w) = can_be_held_weakly(&arg(a, 0)) else {
                return Err(type_error(vm, "WeakRef: invalid target"));
            };
            if let WeakTarget::Obj(o) = &w {
                vm.kept_alive.push(*o);
            }
            let Value::Obj(o) = t else { unreachable!() };
            vm.heap.get_mut(o).kind = Kind::WeakRef(Some(w));
            Ok(Value::Obj(o))
        },
        1,
    );
    vm.define_native(
        wrp,
        "deref",
        |vm, t, _| {
            let target = match &t {
                Value::Obj(o) => match &vm.heap.get(*o).kind {
                    Kind::WeakRef(w) => w.clone(),
                    _ => {
                        return Err(type_error(
                            vm,
                            "WeakRef.prototype.deref called on incompatible receiver",
                        ))
                    }
                },
                _ => {
                    return Err(type_error(
                        vm,
                        "WeakRef.prototype.deref called on incompatible receiver",
                    ))
                }
            };
            match target {
                Some(w) => {
                    if let WeakTarget::Obj(o) = &w {
                        vm.kept_alive.push(*o);
                    }
                    Ok(w.value())
                }
                None => Ok(Value::Undefined),
            }
        },
        0,
    );

    // ----- FinalizationRegistry -----
    let (_, frp) = ctor_with_proto(
        vm,
        "FinalizationRegistry",
        |vm, t, a| {
            if !vm.constructing {
                return Err(type_error(
                    vm,
                    "Constructor FinalizationRegistry requires 'new'",
                ));
            }
            let cb = arg(a, 0);
            if !vm.is_callable(&cb) {
                return Err(type_error(
                    vm,
                    "FinalizationRegistry: cleanup must be callable",
                ));
            }
            let Value::Obj(o) = t else { unreachable!() };
            vm.heap.get_mut(o).kind = Kind::FinReg(Box::new(FinRegData {
                cleanup: cb,
                cells: vec![],
            }));
            Ok(Value::Obj(o))
        },
        1,
    );
    vm.define_native(
        frp,
        "register",
        |vm, t, a| {
            fin_reg(vm, &t, "register")?;
            let Some(target) = can_be_held_weakly(&arg(a, 0)) else {
                return Err(type_error(vm, "FinalizationRegistry.prototype.register: invalid target"));
            };
            let held = arg(a, 1);
            if target.same(&held) {
                return Err(type_error(vm, "FinalizationRegistry.prototype.register: target and holdings must not be the same"));
            }
            let token = match arg(a, 2) {
                Value::Undefined => None,
                v => match can_be_held_weakly(&v) {
                    Some(w) => Some(w),
                    None => return Err(type_error(vm, "FinalizationRegistry.prototype.register: invalid unregister token")),
                },
            };
            fin_reg(vm, &t, "register")?.cells.push((target, held, token));
            Ok(Value::Undefined)
        },
        2,
    );
    vm.define_native(
        frp,
        "unregister",
        |vm, t, a| {
            fin_reg(vm, &t, "unregister")?;
            let tok = arg(a, 0);
            if can_be_held_weakly(&tok).is_none() {
                return Err(type_error(
                    vm,
                    "FinalizationRegistry.prototype.unregister: invalid unregister token",
                ));
            }
            let d = fin_reg(vm, &t, "unregister")?;
            let before = d.cells.len();
            d.cells
                .retain(|(_, _, k)| !k.as_ref().is_some_and(|k| k.same(&tok)));
            Ok(Value::Bool(d.cells.len() != before))
        },
        1,
    );
    vm.define_native(
        frp,
        "cleanupSome",
        |vm, t, _| {
            fin_reg(vm, &t, "cleanupSome")?;
            Ok(Value::Undefined)
        },
        0,
    );

    // ----- Object.groupBy -----
    if let Value::Obj(oc) = vm.get_own_global("Object") {
        vm.define_native(
            oc,
            "groupBy",
            |vm, _, a| {
                let groups = group_by(vm, &arg(a, 0), &arg(a, 1), true)?;
                let o = vm.alloc(None, Kind::Ordinary);
                for (k, list) in groups {
                    let arr = vm.new_array(list);
                    let pk = key_of_value(k);
                    vm.heap
                        .get_mut(o)
                        .props
                        .set(pk, Value::Obj(arr), DEFAULT_FLAGS);
                }
                Ok(Value::Obj(o))
            },
            2,
        );
    }
}

fn fin_reg<'a>(vm: &'a mut Vm, t: &Value, what: &str) -> Result<&'a mut FinRegData, Abrupt> {
    let ok = matches!(t, Value::Obj(o) if matches!(vm.heap.get(*o).kind, Kind::FinReg(_)));
    if !ok {
        return Err(type_error(
            vm,
            &format!("FinalizationRegistry.prototype.{what} called on incompatible receiver"),
        ));
    }
    let Value::Obj(o) = t else { unreachable!() };
    match &mut vm.heap.get_mut(*o).kind {
        Kind::FinReg(d) => Ok(d),
        _ => unreachable!(),
    }
}

fn weak_insert(d: &mut WeakData, w: WeakTarget, v: Value) {
    match w {
        WeakTarget::Obj(o) => {
            d.objs.insert(o, v);
        }
        WeakTarget::Sym(s) => match d
            .syms
            .iter_mut()
            .find(|(x, _)| std::rc::Rc::ptr_eq(&x.0, &s.0))
        {
            Some(e) => e.1 = v,
            None => d.syms.push((s, v)),
        },
    }
}

fn weak_has(d: &WeakData, k: &Value) -> bool {
    match k {
        Value::Obj(o) => d.objs.contains_key(o),
        Value::Sym(s) => d.syms.iter().any(|(x, _)| std::rc::Rc::ptr_eq(&x.0, &s.0)),
        _ => false,
    }
}

fn weak_delete(d: &mut WeakData, k: &Value) -> bool {
    match k {
        Value::Obj(o) => d.objs.remove(o).is_some(),
        Value::Sym(s) => {
            let before = d.syms.len();
            d.syms.retain(|(x, _)| !std::rc::Rc::ptr_eq(&x.0, &s.0));
            d.syms.len() != before
        }
        _ => false,
    }
}
