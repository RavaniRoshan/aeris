//! The Iterator constructor and iterator helpers (ECMA-262 27.1.3, ES2025), plus
//! Iterator.concat (ES2026).
//!
//! Helper objects (`Kind::IterHelper`) are native state machines standing in for the spec's
//! closure-based generators: `state` mirrors [[GeneratorState]] so re-entrant `next`/`return`
//! calls throw like a running generator, and `return` closes the underlying iterator(s).
use crate::builtins_array::{
    get_method, iter_result, iterator_close, iterator_close_on_error, iterator_step_value,
    to_integer_or_infinity, IterRecord,
};
use crate::vm::*;

fn arg(a: &[Value], i: usize) -> Value {
    a.get(i).cloned().unwrap_or(Value::Undefined)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HelperOp {
    Map,
    Filter,
    Take,
    Drop,
    FlatMap,
    Concat,
    /// %WrapForValidIteratorPrototype% instance (Iterator.from).
    Wrap,
}

pub const START: u8 = 0;
pub const SUSPENDED: u8 = 1;
pub const RUNNING: u8 = 2;
pub const DONE: u8 = 3;

pub struct HelperState {
    pub op: HelperOp,
    /// Underlying iterator record (for concat: the current inner iterator, if any).
    pub iter: Value,
    pub next: Value,
    pub func: Value,
    pub counter: f64,
    /// take/drop: remaining count (may be +Infinity).
    pub limit: f64,
    /// flatMap: the active inner iterator record.
    pub inner: Option<(Value, Value)>,
    /// concat: [iterable, open method] pairs and the next pair to open.
    pub items: Vec<Value>,
    pub pos: usize,
    pub state: u8,
}

impl HelperState {
    pub fn values(&self) -> impl Iterator<Item = &Value> {
        [&self.iter, &self.next, &self.func]
            .into_iter()
            .chain(self.inner.iter().flat_map(|(a, b)| [a, b]))
            .chain(self.items.iter())
    }
}

fn type_error(vm: &mut Vm, m: &str) -> Abrupt {
    vm.error("TypeError", m.into())
}

fn helper(vm: &mut Vm, o: ObjRef) -> &mut HelperState {
    match &mut vm.heap.get_mut(o).kind {
        Kind::IterHelper(h) => h,
        _ => unreachable!("not an iterator helper"),
    }
}

/// GetIteratorDirect (7.4.2).
fn get_iterator_direct(vm: &mut Vm, o: &Value) -> Result<IterRecord, Abrupt> {
    let next = vm.get(o, &key("next"))?;
    Ok(IterRecord {
        iterator: o.clone(),
        next,
    })
}

/// GetIteratorFlattenable (7.4.6). `strings`: iterate-string-primitives.
fn get_iterator_flattenable(vm: &mut Vm, v: &Value, strings: bool) -> Result<IterRecord, Abrupt> {
    if !matches!(v, Value::Obj(_)) && !(strings && matches!(v, Value::Str(_))) {
        return Err(type_error(vm, "value is not an object"));
    }
    let k = PKey::Y(vm.wks.iterator.clone());
    let it = match get_method(vm, v, &k)? {
        None => v.clone(),
        Some(m) => vm.call(&m, v.clone(), &[])?,
    };
    if !matches!(it, Value::Obj(_)) {
        return Err(type_error(vm, "iterator is not an object"));
    }
    get_iterator_direct(vm, &it)
}

fn rec_of(iter: &Value, next: &Value) -> IterRecord {
    IterRecord {
        iterator: iter.clone(),
        next: next.clone(),
    }
}

/// IteratorStep (7.4.6): Ok(false) when done (the value is not read).
fn iterator_step(vm: &mut Vm, rec: &IterRecord) -> Result<bool, Abrupt> {
    let r = vm.call(&rec.next, rec.iterator.clone(), &[])?;
    if !matches!(r, Value::Obj(_)) {
        return Err(type_error(vm, "Iterator result is not an object"));
    }
    let d = vm.get(&r, &key("done"))?;
    Ok(!vm.truthy(&d))
}

/// One step of a helper: Some(value) to yield, None when finished.
fn helper_step(vm: &mut Vm, o: ObjRef) -> Result<Option<Value>, Abrupt> {
    let (op, iter, next, func) = {
        let h = helper(vm, o);
        (h.op, h.iter.clone(), h.next.clone(), h.func.clone())
    };
    let rec = rec_of(&iter, &next);
    let mut counter = helper(vm, o).counter;
    let bump = |vm: &mut Vm, c: &mut f64| {
        *c += 1.0;
        helper(vm, o).counter = *c;
    };
    match op {
        HelperOp::Map => {
            let Some(v) = iterator_step_value(vm, &rec)? else {
                return Ok(None);
            };
            match vm.call(&func, Value::Undefined, &[v, Value::Num(counter)]) {
                Ok(m) => {
                    bump(vm, &mut counter);
                    Ok(Some(m))
                }
                Err(e) => Err(iterator_close_on_error(vm, &rec, e)),
            }
        }
        HelperOp::Filter => loop {
            let Some(v) = iterator_step_value(vm, &rec)? else {
                return Ok(None);
            };
            vm.temp_roots.push(v.clone());
            let r = vm.call(&func, Value::Undefined, &[v.clone(), Value::Num(counter)]);
            vm.temp_roots.pop();
            match r {
                Ok(sel) => {
                    bump(vm, &mut counter);
                    if vm.truthy(&sel) {
                        return Ok(Some(v));
                    }
                }
                Err(e) => return Err(iterator_close_on_error(vm, &rec, e)),
            }
        },
        HelperOp::Take => {
            let remaining = helper(vm, o).limit;
            if remaining == 0.0 {
                iterator_close(vm, &rec)?;
                return Ok(None);
            }
            if remaining != f64::INFINITY {
                helper(vm, o).limit = remaining - 1.0;
            }
            iterator_step_value(vm, &rec)
        }
        HelperOp::Drop => {
            if helper(vm, o).limit > 0.0 {
                loop {
                    let remaining = helper(vm, o).limit;
                    if remaining <= 0.0 {
                        break;
                    }
                    if remaining != f64::INFINITY {
                        helper(vm, o).limit = remaining - 1.0;
                    }
                    if !iterator_step(vm, &rec)? {
                        return Ok(None);
                    }
                }
            }
            iterator_step_value(vm, &rec)
        }
        HelperOp::FlatMap => loop {
            if let Some((ii, inext)) = helper(vm, o).inner.clone() {
                let irec = rec_of(&ii, &inext);
                match iterator_step_value(vm, &irec) {
                    Ok(Some(v)) => return Ok(Some(v)),
                    Ok(None) => helper(vm, o).inner = None,
                    Err(e) => return Err(iterator_close_on_error(vm, &rec, e)),
                }
                continue;
            }
            let Some(v) = iterator_step_value(vm, &rec)? else {
                return Ok(None);
            };
            let mapped = match vm.call(&func, Value::Undefined, &[v, Value::Num(counter)]) {
                Ok(m) => m,
                Err(e) => return Err(iterator_close_on_error(vm, &rec, e)),
            };
            vm.temp_roots.push(mapped.clone());
            let inner = get_iterator_flattenable(vm, &mapped, false);
            vm.temp_roots.pop();
            match inner {
                Ok(r) => helper(vm, o).inner = Some((r.iterator, r.next)),
                Err(e) => return Err(iterator_close_on_error(vm, &rec, e)),
            }
            bump(vm, &mut counter);
        },
        HelperOp::Concat => loop {
            if let Some((ii, inext)) = helper(vm, o).inner.clone() {
                match iterator_step_value(vm, &rec_of(&ii, &inext))? {
                    Some(v) => return Ok(Some(v)),
                    None => helper(vm, o).inner = None,
                }
                continue;
            }
            let (pos, n) = {
                let h = helper(vm, o);
                (h.pos, h.items.len() / 2)
            };
            if pos >= n {
                return Ok(None);
            }
            let (iterable, method) = {
                let h = helper(vm, o);
                h.pos += 1;
                (h.items[2 * pos].clone(), h.items[2 * pos + 1].clone())
            };
            let it = vm.call(&method, iterable, &[])?;
            if !matches!(it, Value::Obj(_)) {
                return Err(type_error(vm, "iterator is not an object"));
            }
            vm.temp_roots.push(it.clone());
            let r = get_iterator_direct(vm, &it);
            vm.temp_roots.pop();
            let r = r?;
            helper(vm, o).inner = Some((r.iterator, r.next));
        },
        HelperOp::Wrap => unreachable!(),
    }
}

fn this_helper(vm: &mut Vm, t: &Value) -> Result<ObjRef, Abrupt> {
    match t {
        Value::Obj(o) => match &vm.heap.get(*o).kind {
            Kind::IterHelper(h) if h.op != HelperOp::Wrap => Ok(*o),
            _ => Err(type_error(
                vm,
                "Iterator Helper method called on incompatible receiver",
            )),
        },
        _ => Err(type_error(
            vm,
            "Iterator Helper method called on incompatible receiver",
        )),
    }
}

/// %IteratorHelperPrototype%.next (27.1.2.1.1).
fn helper_next(vm: &mut Vm, t: Value, _a: &[Value]) -> Result<Value, Abrupt> {
    let o = this_helper(vm, &t)?;
    match helper(vm, o).state {
        RUNNING => return Err(type_error(vm, "Generator is already running")),
        DONE => return Ok(iter_result(vm, Value::Undefined, true)),
        _ => {}
    }
    helper(vm, o).state = RUNNING;
    let base = vm.temp_roots.len();
    vm.temp_roots.push(t.clone());
    let r = helper_step(vm, o);
    vm.temp_roots.truncate(base);
    match r {
        Ok(Some(v)) => {
            helper(vm, o).state = SUSPENDED;
            Ok(iter_result(vm, v, false))
        }
        Ok(None) => {
            helper(vm, o).state = DONE;
            Ok(iter_result(vm, Value::Undefined, true))
        }
        Err(e) => {
            helper(vm, o).state = DONE;
            Err(e)
        }
    }
}

/// %IteratorHelperPrototype%.return (27.1.2.1.2).
fn helper_return(vm: &mut Vm, t: Value, _a: &[Value]) -> Result<Value, Abrupt> {
    let o = this_helper(vm, &t)?;
    let (state, op, iter, next, inner) = {
        let h = helper(vm, o);
        (
            h.state,
            h.op,
            h.iter.clone(),
            h.next.clone(),
            h.inner.clone(),
        )
    };
    match state {
        RUNNING => return Err(type_error(vm, "Generator is already running")),
        DONE => return Ok(iter_result(vm, Value::Undefined, true)),
        _ => {}
    }
    helper(vm, o).state = if state == START { DONE } else { RUNNING };
    let base = vm.temp_roots.len();
    vm.temp_roots.push(t.clone());
    let rec = rec_of(&iter, &next);
    let r = (|| {
        match op {
            HelperOp::Concat => {
                if let Some((ii, inext)) = inner {
                    iterator_close(vm, &rec_of(&ii, &inext))?;
                }
            }
            HelperOp::FlatMap if state != START && inner.is_some() => {
                let (ii, inext) = inner.unwrap();
                if let Err(e) = iterator_close(vm, &rec_of(&ii, &inext)) {
                    return Err(iterator_close_on_error(vm, &rec, e));
                }
                iterator_close(vm, &rec)?;
            }
            _ => iterator_close(vm, &rec)?,
        }
        Ok(())
    })();
    vm.temp_roots.truncate(base);
    helper(vm, o).state = DONE;
    r?;
    Ok(iter_result(vm, Value::Undefined, true))
}

fn new_helper(vm: &mut Vm, st: HelperState) -> Value {
    let p = vm.iterator_helper_proto;
    Value::Obj(vm.alloc(p, Kind::IterHelper(Box::new(st))))
}

fn this_object(vm: &mut Vm, t: &Value, name: &str) -> Result<(), Abrupt> {
    if matches!(t, Value::Obj(_)) {
        Ok(())
    } else {
        Err(type_error(
            vm,
            &format!("Iterator.prototype.{name} called on non-object"),
        ))
    }
}

/// Argument validation failure: close the receiver (IteratorClose with a throw completion).
fn close_with(vm: &mut Vm, t: &Value, e: Abrupt) -> Abrupt {
    let rec = IterRecord {
        iterator: t.clone(),
        next: Value::Undefined,
    };
    iterator_close_on_error(vm, &rec, e)
}

fn require_callable(vm: &mut Vm, t: &Value, f: &Value, name: &str) -> Result<(), Abrupt> {
    if vm.is_callable(f) {
        return Ok(());
    }
    let e = type_error(
        vm,
        &format!("Iterator.prototype.{name}: argument is not a function"),
    );
    Err(close_with(vm, t, e))
}

fn lazy_method(vm: &mut Vm, t: Value, a: &[Value], op: HelperOp) -> Result<Value, Abrupt> {
    let name = vm.native_name;
    this_object(vm, &t, name)?;
    let func = arg(a, 0);
    let mut limit = 0.0;
    match op {
        HelperOp::Take | HelperOp::Drop => {
            let n = match vm.to_number(&func) {
                Ok(n) => n,
                Err(e) => return Err(close_with(vm, &t, e)),
            };
            if n.is_nan() {
                let e = vm.error("RangeError", format!("{name} limit must be a number"));
                return Err(close_with(vm, &t, e));
            }
            limit = to_integer_or_infinity(vm, &Value::Num(n))?;
            if limit < 0.0 || (limit != f64::INFINITY && limit > 9007199254740991.0) {
                let e = vm.error(
                    "RangeError",
                    format!("{name} limit must be a non-negative safe integer or Infinity"),
                );
                return Err(close_with(vm, &t, e));
            }
        }
        _ => require_callable(vm, &t, &func, name)?,
    }
    let rec = get_iterator_direct(vm, &t)?;
    let st = HelperState {
        op,
        iter: rec.iterator,
        next: rec.next,
        func: if matches!(op, HelperOp::Take | HelperOp::Drop) {
            Value::Undefined
        } else {
            func
        },
        counter: 0.0,
        limit,
        inner: None,
        items: vec![],
        pos: 0,
        state: START,
    };
    Ok(new_helper(vm, st))
}

/// reduce/toArray/forEach/some/every/find (27.1.4.x).
fn eager_method(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let name = vm.native_name;
    this_object(vm, &t, name)?;
    let func = arg(a, 0);
    if name != "toArray" {
        require_callable(vm, &t, &func, name)?;
    }
    let rec = get_iterator_direct(vm, &t)?;
    let base = vm.temp_roots.len();
    vm.temp_roots.push(rec.next.clone());
    let r = (|| {
        let mut counter = 0.0;
        let mut acc = Value::Undefined;
        let mut out = vec![];
        if name == "reduce" {
            if a.len() >= 2 {
                acc = a[1].clone();
            } else {
                let Some(v) = iterator_step_value(vm, &rec)? else {
                    return Err(type_error(
                        vm,
                        "Reduce of empty iterator with no initial value",
                    ));
                };
                acc = v;
                counter = 1.0;
            }
            vm.temp_roots.push(acc.clone());
        }
        let acc_slot = vm.temp_roots.len().wrapping_sub(1);
        loop {
            let Some(v) = iterator_step_value(vm, &rec)? else {
                return Ok(match name {
                    "toArray" => Value::Obj(vm.new_array(out)),
                    "reduce" => acc,
                    "every" => Value::Bool(true),
                    "some" => Value::Bool(false),
                    _ => Value::Undefined,
                });
            };
            if name == "toArray" {
                vm.temp_roots.push(v.clone());
                out.push(v);
                continue;
            }
            vm.temp_roots.push(v.clone());
            let args = if name == "reduce" {
                vec![acc.clone(), v.clone(), Value::Num(counter)]
            } else {
                vec![v.clone(), Value::Num(counter)]
            };
            let r = vm.call(&func, Value::Undefined, &args);
            vm.temp_roots.pop();
            let r = match r {
                Ok(r) => r,
                Err(e) => return Err(iterator_close_on_error(vm, &rec, e)),
            };
            match name {
                "reduce" => {
                    acc = r;
                    vm.temp_roots[acc_slot] = acc.clone();
                }
                "some" if vm.truthy(&r) => {
                    iterator_close(vm, &rec)?;
                    return Ok(Value::Bool(true));
                }
                "every" if !vm.truthy(&r) => {
                    iterator_close(vm, &rec)?;
                    return Ok(Value::Bool(false));
                }
                "find" if vm.truthy(&r) => {
                    iterator_close(vm, &rec)?;
                    return Ok(v);
                }
                _ => {}
            }
            counter += 1.0;
        }
    })();
    vm.temp_roots.truncate(base);
    r
}

/// SetterThatIgnoresPrototypeProperties (27.1.4.x helper).
fn setter_ignoring_proto(vm: &mut Vm, t: &Value, p: PKey, v: Value) -> Result<Value, Abrupt> {
    let Value::Obj(o) = t else {
        return Err(type_error(vm, "setter called on non-object"));
    };
    if *o == vm.intr.iterator_proto {
        return Err(type_error(
            vm,
            "Cannot assign to this property of Iterator.prototype",
        ));
    }
    let o = *o;
    if vm.x_get_own_property(o, &p)?.is_none() {
        let d = crate::props::PropDesc::data(v, DEFAULT_FLAGS);
        if !vm.define_own_property(o, p, d)? {
            return Err(type_error(vm, "Cannot define property"));
        }
    } else {
        vm.set_strict(t, p, v)?;
    }
    Ok(Value::Undefined)
}

pub fn install(vm: &mut Vm) {
    let ip = vm.intr.iterator_proto;
    let g = vm.global;
    // %Iterator% (27.1.3.1): abstract; subclasses construct through it.
    let c = vm.native(
        "Iterator",
        |vm, _t, _a| {
            let nt = vm.native_new_target.clone();
            let me = vm.get_own_global("Iterator");
            if !vm.constructing || matches!(nt, Value::Undefined) || strict_equals(&nt, &me) {
                return Err(type_error(
                    vm,
                    "Abstract class Iterator not directly constructable",
                ));
            }
            Ok(_t)
        },
        0,
        true,
    );
    vm.heap
        .get_mut(c)
        .props
        .define(key("prototype"), Value::Obj(ip), 0);
    vm.heap
        .get_mut(g)
        .props
        .define(key("Iterator"), Value::Obj(c), HIDDEN);

    // Iterator.prototype.constructor / @@toStringTag: accessors (ES2025 web-compat shape).
    let gc = vm.native(
        "get constructor",
        |vm, _, _| Ok(vm.get_own_global("Iterator")),
        0,
        false,
    );
    let sc = vm.native(
        "set constructor",
        |vm, t, a| setter_ignoring_proto(vm, &t, key("constructor"), arg(a, 0)),
        1,
        false,
    );
    vm.heap.get_mut(ip).props.remove(&key("constructor"));
    vm.define_accessor(ip, key("constructor"), Value::Obj(gc), true, CONFIGURABLE);
    vm.define_accessor(ip, key("constructor"), Value::Obj(sc), false, CONFIGURABLE);
    let tag = PKey::Y(vm.wks.to_string_tag.clone());
    let gt = vm.native(
        "get [Symbol.toStringTag]",
        |_, _, _| Ok(js("Iterator")),
        0,
        false,
    );
    let st = vm.native(
        "set [Symbol.toStringTag]",
        |vm, t, a| {
            let k = PKey::Y(vm.wks.to_string_tag.clone());
            setter_ignoring_proto(vm, &t, k, arg(a, 0))
        },
        1,
        false,
    );
    vm.define_accessor(ip, tag.clone(), Value::Obj(gt), true, CONFIGURABLE);
    vm.define_accessor(ip, tag.clone(), Value::Obj(st), false, CONFIGURABLE);

    vm.define_native(
        ip,
        "map",
        |vm, t, a| lazy_method(vm, t, a, HelperOp::Map),
        1,
    );
    vm.define_native(
        ip,
        "filter",
        |vm, t, a| lazy_method(vm, t, a, HelperOp::Filter),
        1,
    );
    vm.define_native(
        ip,
        "take",
        |vm, t, a| lazy_method(vm, t, a, HelperOp::Take),
        1,
    );
    vm.define_native(
        ip,
        "drop",
        |vm, t, a| lazy_method(vm, t, a, HelperOp::Drop),
        1,
    );
    vm.define_native(
        ip,
        "flatMap",
        |vm, t, a| lazy_method(vm, t, a, HelperOp::FlatMap),
        1,
    );
    vm.define_native(ip, "reduce", eager_method, 1);
    vm.define_native(ip, "toArray", eager_method, 0);
    vm.define_native(ip, "forEach", eager_method, 1);
    vm.define_native(ip, "some", eager_method, 1);
    vm.define_native(ip, "every", eager_method, 1);
    vm.define_native(ip, "find", eager_method, 1);

    // %IteratorHelperPrototype% (27.1.2.1).
    let hp = vm.alloc(Some(ip), Kind::Ordinary);
    vm.host_roots.push(hp);
    vm.iterator_helper_proto = Some(hp);
    vm.define_native(hp, "next", helper_next, 0);
    vm.define_native(hp, "return", helper_return, 0);
    vm.heap
        .get_mut(hp)
        .props
        .define(tag, js("Iterator Helper"), CONFIGURABLE);

    // %WrapForValidIteratorPrototype% (27.1.3.2.1.1).
    let wp = vm.alloc(Some(ip), Kind::Ordinary);
    vm.host_roots.push(wp);
    vm.wrap_for_valid_iterator_proto = Some(wp);
    fn wrapped(vm: &mut Vm, t: &Value) -> Result<(Value, Value), Abrupt> {
        match t {
            Value::Obj(o) => match &vm.heap.get(*o).kind {
                Kind::IterHelper(h) if h.op == HelperOp::Wrap => {
                    Ok((h.iter.clone(), h.next.clone()))
                }
                _ => Err(type_error(vm, "incompatible receiver")),
            },
            _ => Err(type_error(vm, "incompatible receiver")),
        }
    }
    vm.define_native(
        wp,
        "next",
        |vm, t, _| {
            let (it, next) = wrapped(vm, &t)?;
            vm.call(&next, it, &[])
        },
        0,
    );
    vm.define_native(
        wp,
        "return",
        |vm, t, _| {
            let (it, _) = wrapped(vm, &t)?;
            match get_method(vm, &it, &key("return"))? {
                None => Ok(iter_result(vm, Value::Undefined, true)),
                Some(f) => vm.call(&f, it, &[]),
            }
        },
        0,
    );

    // Iterator.from (27.1.3.2.1).
    vm.define_native(
        c,
        "from",
        |vm, _, a| {
            let rec = get_iterator_flattenable(vm, &arg(a, 0), true)?;
            let ctor = vm.get_own_global("Iterator");
            vm.temp_roots.push(rec.iterator.clone());
            vm.temp_roots.push(rec.next.clone());
            let r = (|| {
                if vm.ordinary_has_instance(&ctor, &rec.iterator)? {
                    return Ok(rec.iterator.clone());
                }
                let p = vm.wrap_for_valid_iterator_proto;
                let st = HelperState {
                    op: HelperOp::Wrap,
                    iter: rec.iterator.clone(),
                    next: rec.next.clone(),
                    func: Value::Undefined,
                    counter: 0.0,
                    limit: 0.0,
                    inner: None,
                    items: vec![],
                    pos: 0,
                    state: START,
                };
                Ok(Value::Obj(vm.alloc(p, Kind::IterHelper(Box::new(st)))))
            })();
            vm.temp_roots.truncate(vm.temp_roots.len() - 2);
            r
        },
        1,
    );

    // Iterator.concat (ES2026, 27.1.3.2.x).
    vm.define_native(
        c,
        "concat",
        |vm, _, a| {
            let mut items = vec![];
            let k = PKey::Y(vm.wks.iterator.clone());
            let base = vm.temp_roots.len();
            let r = (|| {
                for it in a {
                    if !matches!(it, Value::Obj(_)) {
                        return Err(type_error(vm, "Iterator.concat: argument is not an object"));
                    }
                    let Some(m) = get_method(vm, it, &k)? else {
                        return Err(type_error(vm, "Iterator.concat: argument is not iterable"));
                    };
                    vm.temp_roots.push(m.clone());
                    items.push(it.clone());
                    items.push(m);
                }
                Ok(())
            })();
            vm.temp_roots.truncate(base);
            r?;
            let st = HelperState {
                op: HelperOp::Concat,
                iter: Value::Undefined,
                next: Value::Undefined,
                func: Value::Undefined,
                counter: 0.0,
                limit: 0.0,
                inner: None,
                items,
                pos: 0,
                state: START,
            };
            Ok(new_helper(vm, st))
        },
        0,
    );
}
