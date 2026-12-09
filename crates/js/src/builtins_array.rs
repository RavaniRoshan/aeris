//! Array constructor statics, Array.prototype (ECMA-262 23.1) and the built-in Array/String
//! iterators (23.1.5, 22.1.5). Methods are generic: they operate on any object through
//! [[Get]]/[[Set]]/HasProperty/DeletePropertyOrThrow, with fast paths for dense element reads.
use crate::props::{same_value, PropDesc};
use crate::vm::*;

pub const MAX_SAFE: f64 = 9007199254740991.0;

fn arg(a: &[Value], i: usize) -> Value {
    a.get(i).cloned().unwrap_or(Value::Undefined)
}

fn ikey(i: f64) -> PKey {
    key(&(i as u64).to_string())
}

fn type_error(vm: &mut Vm, m: String) -> Abrupt {
    vm.error("TypeError", m)
}

/// Run `f` with `roots` kept alive; every temp root pushed inside is released afterwards.
pub fn rooted<R>(
    vm: &mut Vm,
    roots: &[Value],
    f: impl FnOnce(&mut Vm) -> Result<R, Abrupt>,
) -> Result<R, Abrupt> {
    let base = vm.temp_roots.len();
    vm.temp_roots.extend_from_slice(roots);
    let r = f(vm);
    vm.temp_roots.truncate(base);
    r
}

/// ToIntegerOrInfinity (7.1.5).
pub fn to_integer_or_infinity(vm: &mut Vm, v: &Value) -> Result<f64, Abrupt> {
    let n = vm.to_number(v)?;
    Ok(if n.is_nan() {
        0.0
    } else if n.is_infinite() {
        n
    } else {
        n.trunc() + 0.0
    })
}

/// ToLength (7.1.20).
pub fn to_length(vm: &mut Vm, v: &Value) -> Result<f64, Abrupt> {
    Ok(to_integer_or_infinity(vm, v)?.clamp(0.0, MAX_SAFE))
}

/// LengthOfArrayLike (7.3.19).
pub fn length_of(vm: &mut Vm, o: ObjRef) -> Result<f64, Abrupt> {
    if let Kind::Array(items) = &vm.heap.get(o).kind {
        return Ok(items.len() as f64);
    }
    let l = vm.get(&Value::Obj(o), &key("length"))?;
    to_length(vm, &l)
}

fn get_i(vm: &mut Vm, o: ObjRef, i: f64) -> Result<Value, Abrupt> {
    if let Kind::Array(items) = &vm.heap.get(o).kind {
        if let Some(v) = items.get(i as usize) {
            if !matches!(v, Value::Empty) && i < items.len() as f64 {
                return Ok(v.clone());
            }
        }
    }
    vm.get(&Value::Obj(o), &ikey(i))
}

fn has_i(vm: &mut Vm, o: ObjRef, i: f64) -> Result<bool, Abrupt> {
    if let Kind::Array(items) = &vm.heap.get(o).kind {
        if i < items.len() as f64 && !matches!(items[i as usize], Value::Empty) {
            return Ok(true);
        }
    }
    vm.x_has_property(o, &ikey(i))
}

fn set_i(vm: &mut Vm, o: ObjRef, i: f64, v: Value) -> Result<(), Abrupt> {
    vm.set_strict(&Value::Obj(o), ikey(i), v)
}

fn set_len(vm: &mut Vm, o: ObjRef, n: f64) -> Result<(), Abrupt> {
    vm.set_strict(&Value::Obj(o), key("length"), Value::Num(n))
}

/// CreateDataPropertyOrThrow (7.3.7).
fn create_i(vm: &mut Vm, o: ObjRef, i: f64, v: Value) -> Result<(), Abrupt> {
    if !vm.define_own_property(o, ikey(i), PropDesc::data(v, DEFAULT_FLAGS))? {
        return Err(type_error(
            vm,
            format!("Cannot add property {i}, object is not extensible"),
        ));
    }
    Ok(())
}

/// DeletePropertyOrThrow (7.3.10).
fn delete_i(vm: &mut Vm, o: ObjRef, i: f64) -> Result<(), Abrupt> {
    if !vm.x_delete(o, &ikey(i))? {
        return Err(type_error(vm, format!("Cannot delete property '{i}'")));
    }
    Ok(())
}

/// IsArray (7.2.2), seeing through proxies.
pub fn is_array(vm: &mut Vm, v: &Value) -> Result<bool, Abrupt> {
    vm.x_is_array(v)
}

/// ArrayCreate (10.4.2.2).
pub fn array_create(vm: &mut Vm, len: f64) -> Result<ObjRef, Abrupt> {
    if len > u32::MAX as f64 {
        return Err(vm.error("RangeError", "Invalid array length".into()));
    }
    if len > (1u64 << 24) as f64 {
        return Err(vm.error(
            "RangeError",
            "unsupported: array length exceeds dense array limit".into(),
        ));
    }
    Ok(vm.new_array(vec![Value::Empty; len as usize]))
}

/// ArraySpeciesCreate (10.4.2.3).
fn species_create(vm: &mut Vm, o: ObjRef, len: f64) -> Result<ObjRef, Abrupt> {
    if !is_array(vm, &Value::Obj(o))? {
        return array_create(vm, len);
    }
    let mut c = vm.get(&Value::Obj(o), &key("constructor"))?;
    if let Value::Obj(_) = c {
        c = vm.get(&c, &PKey::Y(vm.wks.species.clone()))?;
        if matches!(c, Value::Null) {
            c = Value::Undefined;
        }
    }
    if matches!(c, Value::Undefined) {
        return array_create(vm, len);
    }
    if !vm.is_constructor(&c) {
        return Err(type_error(
            vm,
            "object.constructor[Symbol.species] is not a constructor".into(),
        ));
    }
    match vm.construct(&c, &[Value::Num(len)], "species constructor")? {
        Value::Obj(r) => Ok(r),
        _ => Err(type_error(
            vm,
            "species constructor returned a non-object".into(),
        )),
    }
}

/// Relative index clamp used by slice/splice/fill/copyWithin.
fn rel(vm: &mut Vm, v: &Value, len: f64, default: f64) -> Result<f64, Abrupt> {
    if matches!(v, Value::Undefined) {
        return Ok(default);
    }
    let n = to_integer_or_infinity(vm, v)?;
    Ok(if n < 0.0 {
        (len + n).max(0.0)
    } else {
        n.min(len)
    })
}

fn callable(vm: &mut Vm, f: &Value, what: &str) -> Result<(), Abrupt> {
    if !vm.is_callable(f) {
        let d = crate::inspect(vm, f);
        return Err(type_error(vm, format!("{d} is not a function ({what})")));
    }
    Ok(())
}

fn this_obj(vm: &mut Vm, t: &Value) -> Result<ObjRef, Abrupt> {
    vm.to_object(t)
}

/// CreateIterResultObject (7.4.14).
pub fn iter_result(vm: &mut Vm, value: Value, done: bool) -> Value {
    let o = vm.new_object();
    let h = vm.heap.get_mut(o);
    h.props.set(key("value"), value, DEFAULT_FLAGS);
    h.props.set(key("done"), Value::Bool(done), DEFAULT_FLAGS);
    Value::Obj(o)
}

fn same_value_zero(x: &Value, y: &Value) -> bool {
    match (x, y) {
        (Value::Num(a), Value::Num(b)) => a == b || (a.is_nan() && b.is_nan()),
        _ => same_value(x, y),
    }
}

/// Shared driver for callback methods that visit present elements in ascending order.
/// `step(vm, k, value, callback_result)` returns Some(v) to stop with v.
#[allow(clippy::too_many_arguments)]
fn visit(
    vm: &mut Vm,
    t: &Value,
    a: &[Value],
    name: &str,
    skip_holes: bool,
    reverse: bool,
    mut pre: impl FnMut(&mut Vm, ObjRef, f64) -> Result<(), Abrupt>,
    mut step: impl FnMut(&mut Vm, f64, Value, Value) -> Result<Option<Value>, Abrupt>,
) -> Result<Option<Value>, Abrupt> {
    let o = this_obj(vm, t)?;
    rooted(vm, &[Value::Obj(o)], |vm| {
        let len = length_of(vm, o)?;
        let cb = arg(a, 0);
        callable(vm, &cb, name)?;
        pre(vm, o, len)?;
        let this_arg = arg(a, 1);
        vm.temp_roots.push(cb.clone());
        vm.temp_roots.push(this_arg.clone());
        let mut k = 0.0;
        while k < len {
            let idx = if reverse { len - 1.0 - k } else { k };
            k += 1.0;
            if skip_holes && !has_i(vm, o, idx)? {
                continue;
            }
            let v = get_i(vm, o, idx)?;
            vm.temp_roots.push(v.clone());
            let r = vm.call(
                &cb,
                this_arg.clone(),
                &[v.clone(), Value::Num(idx), Value::Obj(o)],
            )?;
            let out = step(vm, idx, v, r)?;
            vm.temp_roots.pop();
            if out.is_some() {
                return Ok(out);
            }
        }
        Ok(None)
    })
}

/// SortCompare (23.1.3.30.2) for defined, non-hole values.
fn sort_compare(
    vm: &mut Vm,
    x: &Value,
    y: &Value,
    cmp: &Value,
) -> Result<std::cmp::Ordering, Abrupt> {
    use std::cmp::Ordering::*;
    match (x, y) {
        (Value::Undefined, Value::Undefined) => return Ok(Equal),
        (Value::Undefined, _) => return Ok(Greater),
        (_, Value::Undefined) => return Ok(Less),
        _ => {}
    }
    if !matches!(cmp, Value::Undefined) {
        let r = vm.call(cmp, Value::Undefined, &[x.clone(), y.clone()])?;
        let n = vm.to_number(&r)?;
        return Ok(if n < 0.0 {
            Less
        } else if n > 0.0 {
            Greater
        } else {
            Equal
        });
    }
    let xs = vm.to_string(x)?;
    let ys = vm.to_string(y)?;
    Ok(xs.cmp(&ys))
}

/// Stable merge sort with a fallible comparator; all values stay rooted by the caller.
fn merge_sort(vm: &mut Vm, v: Vec<Value>, cmp: &Value) -> Result<Vec<Value>, Abrupt> {
    if v.len() <= 1 {
        return Ok(v);
    }
    let mid = v.len() / 2;
    let mut left = v;
    let right = left.split_off(mid);
    let l = merge_sort(vm, left, cmp)?;
    let r = merge_sort(vm, right, cmp)?;
    let mut out = Vec::with_capacity(l.len() + r.len());
    let (mut i, mut j) = (0, 0);
    while i < l.len() && j < r.len() {
        if sort_compare(vm, &l[i], &r[j], cmp)? == std::cmp::Ordering::Greater {
            out.push(r[j].clone());
            j += 1;
        } else {
            out.push(l[i].clone());
            i += 1;
        }
    }
    out.extend_from_slice(&l[i..]);
    out.extend_from_slice(&r[j..]);
    Ok(out)
}

/// SortIndexedProperties (23.1.3.30.1); values are rooted while sorting.
fn sort_indexed(
    vm: &mut Vm,
    o: ObjRef,
    len: f64,
    cmp: &Value,
    skip_holes: bool,
) -> Result<Vec<Value>, Abrupt> {
    let mut items = vec![];
    let mut k = 0.0;
    while k < len {
        if !skip_holes || has_i(vm, o, k)? {
            let v = get_i(vm, o, k)?;
            vm.temp_roots.push(v.clone());
            items.push(v);
        }
        k += 1.0;
    }
    merge_sort(vm, items, cmp)
}

#[allow(clippy::too_many_arguments)]
fn flatten(
    vm: &mut Vm,
    target: ObjRef,
    source: ObjRef,
    source_len: f64,
    start: f64,
    depth: f64,
    mapper: Option<(&Value, &Value)>,
    nesting: usize,
) -> Result<f64, Abrupt> {
    if nesting > 1000 {
        return Err(vm.error(
            "RangeError",
            "Maximum call stack size exceeded (flat)".into(),
        ));
    }
    let mut target_index = start;
    let mut si = 0.0;
    while si < source_len {
        if has_i(vm, source, si)? {
            let mut e = get_i(vm, source, si)?;
            if let Some((f, t)) = mapper {
                e = vm.call(f, t.clone(), &[e, Value::Num(si), Value::Obj(source)])?;
            }
            vm.temp_roots.push(e.clone());
            match &e {
                Value::Obj(eo) if depth > 0.0 && is_array(vm, &e)? => {
                    let el = length_of(vm, *eo)?;
                    target_index = flatten(
                        vm,
                        target,
                        *eo,
                        el,
                        target_index,
                        depth - 1.0,
                        None,
                        nesting + 1,
                    )?;
                }
                _ => {
                    if target_index >= MAX_SAFE {
                        return Err(type_error(vm, "array length exceeds 2^53-1".into()));
                    }
                    create_i(vm, target, target_index, e.clone())?;
                    target_index += 1.0;
                }
            }
            vm.temp_roots.pop();
        }
        si += 1.0;
    }
    Ok(target_index)
}

/// IsConcatSpreadable (23.1.3.2.1).
fn is_concat_spreadable(vm: &mut Vm, v: &Value) -> Result<bool, Abrupt> {
    if !matches!(v, Value::Obj(_)) {
        return Ok(false);
    }
    let s = vm.get(v, &PKey::Y(vm.wks.is_concat_spreadable.clone()))?;
    if !matches!(s, Value::Undefined) {
        return Ok(vm.truthy(&s));
    }
    is_array(vm, v)
}

fn create_array_iterator(vm: &mut Vm, t: &Value, mode: u8) -> Result<Value, Abrupt> {
    let o = this_obj(vm, t)?;
    let p = vm.intr.array_iter_proto;
    Ok(Value::Obj(vm.alloc(
        Some(p),
        Kind::Iter {
            target: Value::Obj(o),
            index: 0,
            mode,
        },
    )))
}

fn method(vm: &mut Vm, o: ObjRef, name: &'static str, f: NativeFn, arity: u32) -> ObjRef {
    vm.define_native(o, name, f, arity)
}

pub fn install(vm: &mut Vm) {
    let ap = vm.intr.array_proto;
    let ac = match vm.get(&Value::Obj(vm.global), &key("Array")) {
        Ok(Value::Obj(c)) => c,
        _ => unreachable!("Array constructor installed by builtins"),
    };
    install_statics(vm, ac);

    method(
        vm,
        ap,
        "at",
        |vm, t, a| {
            let o = this_obj(vm, &t)?;
            rooted(vm, &[Value::Obj(o)], |vm| {
                let len = length_of(vm, o)?;
                let r = to_integer_or_infinity(vm, &arg(a, 0))?;
                let k = if r >= 0.0 { r } else { len + r };
                if k < 0.0 || k >= len {
                    return Ok(Value::Undefined);
                }
                get_i(vm, o, k)
            })
        },
        1,
    );
    method(
        vm,
        ap,
        "concat",
        |vm, t, a| {
            let o = this_obj(vm, &t)?;
            rooted(vm, &[Value::Obj(o)], |vm| {
                let arr = species_create(vm, o, 0.0)?;
                vm.temp_roots.push(Value::Obj(arr));
                let mut n = 0.0;
                let list: Vec<Value> = std::iter::once(Value::Obj(o))
                    .chain(a.iter().cloned())
                    .collect();
                for e in list {
                    if is_concat_spreadable(vm, &e)? {
                        let Value::Obj(eo) = e else { unreachable!() };
                        let len = length_of(vm, eo)?;
                        if n + len > MAX_SAFE {
                            return Err(type_error(vm, "array length exceeds 2^53-1".into()));
                        }
                        let mut k = 0.0;
                        while k < len {
                            if has_i(vm, eo, k)? {
                                let v = get_i(vm, eo, k)?;
                                create_i(vm, arr, n, v)?;
                            }
                            n += 1.0;
                            k += 1.0;
                        }
                    } else {
                        if n >= MAX_SAFE {
                            return Err(type_error(vm, "array length exceeds 2^53-1".into()));
                        }
                        create_i(vm, arr, n, e)?;
                        n += 1.0;
                    }
                }
                set_len(vm, arr, n)?;
                Ok(Value::Obj(arr))
            })
        },
        1,
    );
    method(
        vm,
        ap,
        "copyWithin",
        |vm, t, a| {
            let o = this_obj(vm, &t)?;
            rooted(vm, &[Value::Obj(o)], |vm| {
                let len = length_of(vm, o)?;
                let mut to = rel(vm, &arg(a, 0), len, 0.0)?;
                let mut from = rel(vm, &arg(a, 1), len, 0.0)?;
                let fin = rel(vm, &arg(a, 2), len, len)?;
                let mut count = (fin - from).min(len - to);
                let dir = if from < to && to < from + count {
                    from += count - 1.0;
                    to += count - 1.0;
                    -1.0
                } else {
                    1.0
                };
                while count > 0.0 {
                    if has_i(vm, o, from)? {
                        let v = get_i(vm, o, from)?;
                        set_i(vm, o, to, v)?;
                    } else {
                        delete_i(vm, o, to)?;
                    }
                    from += dir;
                    to += dir;
                    count -= 1.0;
                }
                Ok(Value::Obj(o))
            })
        },
        2,
    );
    method(
        vm,
        ap,
        "entries",
        |vm, t, _| create_array_iterator(vm, &t, 2),
        0,
    );
    method(
        vm,
        ap,
        "keys",
        |vm, t, _| create_array_iterator(vm, &t, 0),
        0,
    );
    let values = method(
        vm,
        ap,
        "values",
        |vm, t, _| create_array_iterator(vm, &t, 1),
        0,
    );
    let k = PKey::Y(vm.wks.iterator.clone());
    vm.heap
        .get_mut(ap)
        .props
        .define(k, Value::Obj(values), HIDDEN);

    method(
        vm,
        ap,
        "every",
        |vm, t, a| {
            let r = visit(
                vm,
                &t,
                a,
                "every",
                true,
                false,
                |_, _, _| Ok(()),
                |vm, _, _, r| Ok((!vm.truthy(&r)).then_some(Value::Bool(false))),
            )?;
            Ok(r.unwrap_or(Value::Bool(true)))
        },
        1,
    );
    method(
        vm,
        ap,
        "some",
        |vm, t, a| {
            let r = visit(
                vm,
                &t,
                a,
                "some",
                true,
                false,
                |_, _, _| Ok(()),
                |vm, _, _, r| Ok(vm.truthy(&r).then_some(Value::Bool(true))),
            )?;
            Ok(r.unwrap_or(Value::Bool(false)))
        },
        1,
    );
    method(
        vm,
        ap,
        "forEach",
        |vm, t, a| {
            visit(
                vm,
                &t,
                a,
                "forEach",
                true,
                false,
                |_, _, _| Ok(()),
                |_, _, _, _| Ok(None),
            )?;
            Ok(Value::Undefined)
        },
        1,
    );
    method(
        vm,
        ap,
        "map",
        |vm, t, a| {
            let out = std::cell::Cell::new(None);
            visit(
                vm,
                &t,
                a,
                "map",
                true,
                false,
                |vm, o, len| {
                    let arr = species_create(vm, o, len)?;
                    vm.temp_roots.push(Value::Obj(arr));
                    out.set(Some(arr));
                    Ok(())
                },
                |vm, k, _, r| {
                    create_i(vm, out.get().unwrap(), k, r)?;
                    Ok(None)
                },
            )?;
            Ok(Value::Obj(out.get().unwrap()))
        },
        1,
    );
    method(
        vm,
        ap,
        "filter",
        |vm, t, a| {
            let out = std::cell::Cell::new(None);
            let mut to = 0.0;
            visit(
                vm,
                &t,
                a,
                "filter",
                true,
                false,
                |vm, o, _| {
                    let arr = species_create(vm, o, 0.0)?;
                    vm.temp_roots.push(Value::Obj(arr));
                    out.set(Some(arr));
                    Ok(())
                },
                |vm, _, v, r| {
                    if vm.truthy(&r) {
                        create_i(vm, out.get().unwrap(), to, v)?;
                        to += 1.0;
                    }
                    Ok(None)
                },
            )?;
            Ok(Value::Obj(out.get().unwrap()))
        },
        1,
    );
    fn finder(
        vm: &mut Vm,
        t: Value,
        a: &[Value],
        name: &str,
        reverse: bool,
        index: bool,
    ) -> Result<Value, Abrupt> {
        let r = visit(
            vm,
            &t,
            a,
            name,
            false,
            reverse,
            |_, _, _| Ok(()),
            |vm, k, v, r| {
                Ok(vm
                    .truthy(&r)
                    .then_some(if index { Value::Num(k) } else { v }))
            },
        )?;
        Ok(r.unwrap_or(if index {
            Value::Num(-1.0)
        } else {
            Value::Undefined
        }))
    }
    method(
        vm,
        ap,
        "find",
        |vm, t, a| finder(vm, t, a, "find", false, false),
        1,
    );
    method(
        vm,
        ap,
        "findIndex",
        |vm, t, a| finder(vm, t, a, "findIndex", false, true),
        1,
    );
    method(
        vm,
        ap,
        "findLast",
        |vm, t, a| finder(vm, t, a, "findLast", true, false),
        1,
    );
    method(
        vm,
        ap,
        "findLastIndex",
        |vm, t, a| finder(vm, t, a, "findLastIndex", true, true),
        1,
    );

    method(
        vm,
        ap,
        "fill",
        |vm, t, a| {
            let o = this_obj(vm, &t)?;
            rooted(vm, &[Value::Obj(o)], |vm| {
                let len = length_of(vm, o)?;
                let mut k = rel(vm, &arg(a, 1), len, 0.0)?;
                let fin = rel(vm, &arg(a, 2), len, len)?;
                while k < fin {
                    set_i(vm, o, k, arg(a, 0))?;
                    k += 1.0;
                }
                Ok(Value::Obj(o))
            })
        },
        1,
    );
    method(
        vm,
        ap,
        "flat",
        |vm, t, a| {
            let o = this_obj(vm, &t)?;
            rooted(vm, &[Value::Obj(o)], |vm| {
                let len = length_of(vm, o)?;
                let depth = match arg(a, 0) {
                    Value::Undefined => 1.0,
                    d => to_integer_or_infinity(vm, &d)?.max(0.0),
                };
                let arr = species_create(vm, o, 0.0)?;
                vm.temp_roots.push(Value::Obj(arr));
                flatten(vm, arr, o, len, 0.0, depth, None, 0)?;
                Ok(Value::Obj(arr))
            })
        },
        0,
    );
    method(
        vm,
        ap,
        "flatMap",
        |vm, t, a| {
            let o = this_obj(vm, &t)?;
            rooted(vm, &[Value::Obj(o)], |vm| {
                let len = length_of(vm, o)?;
                let f = arg(a, 0);
                callable(vm, &f, "flatMap")?;
                let arr = species_create(vm, o, 0.0)?;
                vm.temp_roots.push(Value::Obj(arr));
                let t2 = arg(a, 1);
                flatten(vm, arr, o, len, 0.0, 1.0, Some((&f, &t2)), 0)?;
                Ok(Value::Obj(arr))
            })
        },
        1,
    );
    method(
        vm,
        ap,
        "includes",
        |vm, t, a| {
            let o = this_obj(vm, &t)?;
            rooted(vm, &[Value::Obj(o)], |vm| {
                let len = length_of(vm, o)?;
                if len == 0.0 {
                    return Ok(Value::Bool(false));
                }
                let n = to_integer_or_infinity(vm, &arg(a, 1))?;
                if n == f64::INFINITY {
                    return Ok(Value::Bool(false));
                }
                let mut k = if n >= 0.0 { n } else { (len + n).max(0.0) };
                let x = arg(a, 0);
                while k < len {
                    let v = get_i(vm, o, k)?;
                    if same_value_zero(&v, &x) {
                        return Ok(Value::Bool(true));
                    }
                    k += 1.0;
                }
                Ok(Value::Bool(false))
            })
        },
        1,
    );
    method(
        vm,
        ap,
        "indexOf",
        |vm, t, a| {
            let o = this_obj(vm, &t)?;
            rooted(vm, &[Value::Obj(o)], |vm| {
                let len = length_of(vm, o)?;
                if len == 0.0 {
                    return Ok(Value::Num(-1.0));
                }
                let n = to_integer_or_infinity(vm, &arg(a, 1))?;
                if n == f64::INFINITY {
                    return Ok(Value::Num(-1.0));
                }
                let mut k = if n >= 0.0 { n } else { (len + n).max(0.0) };
                let x = arg(a, 0);
                while k < len {
                    if has_i(vm, o, k)? {
                        let v = get_i(vm, o, k)?;
                        if strict_equals(&v, &x) {
                            return Ok(Value::Num(k));
                        }
                    }
                    k += 1.0;
                }
                Ok(Value::Num(-1.0))
            })
        },
        1,
    );
    method(
        vm,
        ap,
        "lastIndexOf",
        |vm, t, a| {
            let o = this_obj(vm, &t)?;
            rooted(vm, &[Value::Obj(o)], |vm| {
                let len = length_of(vm, o)?;
                if len == 0.0 {
                    return Ok(Value::Num(-1.0));
                }
                let n = if a.len() > 1 {
                    to_integer_or_infinity(vm, &a[1])?
                } else {
                    len - 1.0
                };
                if n == f64::NEG_INFINITY {
                    return Ok(Value::Num(-1.0));
                }
                let mut k = if n >= 0.0 { n.min(len - 1.0) } else { len + n };
                let x = arg(a, 0);
                while k >= 0.0 {
                    if has_i(vm, o, k)? {
                        let v = get_i(vm, o, k)?;
                        if strict_equals(&v, &x) {
                            return Ok(Value::Num(k));
                        }
                    }
                    k -= 1.0;
                }
                Ok(Value::Num(-1.0))
            })
        },
        1,
    );
    method(
        vm,
        ap,
        "join",
        |vm, t, a| {
            let o = this_obj(vm, &t)?;
            rooted(vm, &[Value::Obj(o)], |vm| {
                let len = length_of(vm, o)?;
                let sep = match arg(a, 0) {
                    Value::Undefined => jstr(","),
                    s => vm.to_string(&s)?,
                };
                join(vm, o, len, &sep, false)
            })
        },
        1,
    );
    method(
        vm,
        ap,
        "toLocaleString",
        |vm, t, _| {
            let o = this_obj(vm, &t)?;
            rooted(vm, &[Value::Obj(o)], |vm| {
                let len = length_of(vm, o)?;
                join(vm, o, len, &jstr(","), true)
            })
        },
        0,
    );
    method(
        vm,
        ap,
        "toString",
        |vm, t, _| {
            let o = this_obj(vm, &t)?;
            rooted(vm, &[Value::Obj(o)], |vm| {
                let f = vm.get(&Value::Obj(o), &key("join"))?;
                if vm.is_callable(&f) {
                    return vm.call(&f, Value::Obj(o), &[]);
                }
                let ots = vm.get(&Value::Obj(vm.intr.object_proto), &key("toString"))?;
                vm.call(&ots, Value::Obj(o), &[])
            })
        },
        0,
    );
    method(
        vm,
        ap,
        "pop",
        |vm, t, _| {
            let o = this_obj(vm, &t)?;
            rooted(vm, &[Value::Obj(o)], |vm| {
                let len = length_of(vm, o)?;
                if len == 0.0 {
                    set_len(vm, o, 0.0)?;
                    return Ok(Value::Undefined);
                }
                let e = get_i(vm, o, len - 1.0)?;
                vm.temp_roots.push(e.clone());
                delete_i(vm, o, len - 1.0)?;
                set_len(vm, o, len - 1.0)?;
                Ok(e)
            })
        },
        0,
    );
    method(
        vm,
        ap,
        "push",
        |vm, t, a| {
            let o = this_obj(vm, &t)?;
            rooted(vm, &[Value::Obj(o)], |vm| {
                let len = length_of(vm, o)?;
                if len + a.len() as f64 > MAX_SAFE {
                    return Err(type_error(vm, "Pushing elements past 2^53-1 length".into()));
                }
                // Fast path: plain extensible dense array with no indexed properties in the map.
                if let Kind::Array(_) = vm.heap.get(o).kind {
                    let ob = vm.heap.get(o);
                    if ob.extensible
                        && !ob.array_len_ro
                        && ob.proto == Some(vm.intr.array_proto)
                        && !has_index_props(vm, vm.intr.array_proto)
                        && !has_index_props(vm, vm.intr.object_proto)
                    {
                        if let Kind::Array(items) = &mut vm.heap.get_mut(o).kind {
                            items.extend_from_slice(a);
                            return Ok(Value::Num(items.len() as f64));
                        }
                    }
                }
                let mut n = len;
                for v in a {
                    set_i(vm, o, n, v.clone())?;
                    n += 1.0;
                }
                set_len(vm, o, n)?;
                Ok(Value::Num(n))
            })
        },
        1,
    );
    fn reducer(vm: &mut Vm, t: Value, a: &[Value], right: bool) -> Result<Value, Abrupt> {
        let o = this_obj(vm, &t)?;
        rooted(vm, &[Value::Obj(o)], |vm| {
            let len = length_of(vm, o)?;
            let cb = arg(a, 0);
            callable(vm, &cb, if right { "reduceRight" } else { "reduce" })?;
            vm.temp_roots.push(cb.clone());
            let at = |k: f64| if right { len - 1.0 - k } else { k };
            let mut k = 0.0;
            let mut acc = if a.len() >= 2 {
                a[1].clone()
            } else {
                loop {
                    if k >= len {
                        return Err(type_error(
                            vm,
                            "Reduce of empty array with no initial value".into(),
                        ));
                    }
                    let i = at(k);
                    k += 1.0;
                    if has_i(vm, o, i)? {
                        break get_i(vm, o, i)?;
                    }
                }
            };
            let slot = vm.temp_roots.len();
            vm.temp_roots.push(acc.clone());
            while k < len {
                let i = at(k);
                k += 1.0;
                if has_i(vm, o, i)? {
                    let v = get_i(vm, o, i)?;
                    acc = vm.call(
                        &cb,
                        Value::Undefined,
                        &[acc.clone(), v, Value::Num(i), Value::Obj(o)],
                    )?;
                    vm.temp_roots[slot] = acc.clone();
                }
            }
            Ok(acc)
        })
    }
    method(vm, ap, "reduce", |vm, t, a| reducer(vm, t, a, false), 1);
    method(vm, ap, "reduceRight", |vm, t, a| reducer(vm, t, a, true), 1);
    method(
        vm,
        ap,
        "reverse",
        |vm, t, _| {
            let o = this_obj(vm, &t)?;
            rooted(vm, &[Value::Obj(o)], |vm| {
                let len = length_of(vm, o)?;
                let middle = (len / 2.0).floor();
                let mut lower = 0.0;
                while lower != middle {
                    let upper = len - lower - 1.0;
                    let le = has_i(vm, o, lower)?;
                    let lv = if le {
                        get_i(vm, o, lower)?
                    } else {
                        Value::Undefined
                    };
                    vm.temp_roots.push(lv.clone());
                    let ue = has_i(vm, o, upper)?;
                    let uv = if ue {
                        get_i(vm, o, upper)?
                    } else {
                        Value::Undefined
                    };
                    vm.temp_roots.push(uv.clone());
                    match (le, ue) {
                        (true, true) => {
                            set_i(vm, o, lower, uv)?;
                            set_i(vm, o, upper, lv)?;
                        }
                        (false, true) => {
                            set_i(vm, o, lower, uv)?;
                            delete_i(vm, o, upper)?;
                        }
                        (true, false) => {
                            delete_i(vm, o, lower)?;
                            set_i(vm, o, upper, lv)?;
                        }
                        (false, false) => {}
                    }
                    vm.temp_roots.truncate(vm.temp_roots.len() - 2);
                    lower += 1.0;
                }
                Ok(Value::Obj(o))
            })
        },
        0,
    );
    method(
        vm,
        ap,
        "shift",
        |vm, t, _| {
            let o = this_obj(vm, &t)?;
            rooted(vm, &[Value::Obj(o)], |vm| {
                let len = length_of(vm, o)?;
                if len == 0.0 {
                    set_len(vm, o, 0.0)?;
                    return Ok(Value::Undefined);
                }
                let first = get_i(vm, o, 0.0)?;
                vm.temp_roots.push(first.clone());
                move_range(vm, o, 1.0, len, -1.0)?;
                delete_i(vm, o, len - 1.0)?;
                set_len(vm, o, len - 1.0)?;
                Ok(first)
            })
        },
        0,
    );
    method(
        vm,
        ap,
        "unshift",
        |vm, t, a| {
            let o = this_obj(vm, &t)?;
            rooted(vm, &[Value::Obj(o)], |vm| {
                let len = length_of(vm, o)?;
                let n = a.len() as f64;
                if n > 0.0 {
                    if len + n > MAX_SAFE {
                        return Err(type_error(vm, "array length exceeds 2^53-1".into()));
                    }
                    let mut k = len;
                    while k > 0.0 {
                        let from = k - 1.0;
                        let to = k + n - 1.0;
                        if has_i(vm, o, from)? {
                            let v = get_i(vm, o, from)?;
                            set_i(vm, o, to, v)?;
                        } else {
                            delete_i(vm, o, to)?;
                        }
                        k -= 1.0;
                    }
                    for (j, v) in a.iter().enumerate() {
                        set_i(vm, o, j as f64, v.clone())?;
                    }
                }
                set_len(vm, o, len + n)?;
                Ok(Value::Num(len + n))
            })
        },
        1,
    );
    method(
        vm,
        ap,
        "slice",
        |vm, t, a| {
            let o = this_obj(vm, &t)?;
            rooted(vm, &[Value::Obj(o)], |vm| {
                let len = length_of(vm, o)?;
                let mut k = rel(vm, &arg(a, 0), len, 0.0)?;
                let fin = rel(vm, &arg(a, 1), len, len)?;
                let count = (fin - k).max(0.0);
                let arr = species_create(vm, o, count)?;
                vm.temp_roots.push(Value::Obj(arr));
                let mut n = 0.0;
                while k < fin {
                    if has_i(vm, o, k)? {
                        let v = get_i(vm, o, k)?;
                        create_i(vm, arr, n, v)?;
                    }
                    k += 1.0;
                    n += 1.0;
                }
                set_len(vm, arr, n)?;
                Ok(Value::Obj(arr))
            })
        },
        2,
    );
    method(
        vm,
        ap,
        "sort",
        |vm, t, a| {
            let cmp = arg(a, 0);
            if !matches!(cmp, Value::Undefined) && !vm.is_callable(&cmp) {
                return Err(type_error(
                    vm,
                    "The comparison function must be either a function or undefined".into(),
                ));
            }
            let o = this_obj(vm, &t)?;
            rooted(vm, &[Value::Obj(o), cmp.clone()], |vm| {
                let len = length_of(vm, o)?;
                let sorted = sort_indexed(vm, o, len, &cmp, true)?;
                let count = sorted.len() as f64;
                for (j, v) in sorted.into_iter().enumerate() {
                    set_i(vm, o, j as f64, v)?;
                }
                let mut j = count;
                while j < len {
                    delete_i(vm, o, j)?;
                    j += 1.0;
                }
                Ok(Value::Obj(o))
            })
        },
        1,
    );
    method(
        vm,
        ap,
        "splice",
        |vm, t, a| {
            let o = this_obj(vm, &t)?;
            rooted(vm, &[Value::Obj(o)], |vm| {
                let len = length_of(vm, o)?;
                let start = rel(vm, &arg(a, 0), len, 0.0)?;
                let items: &[Value] = if a.len() > 2 { &a[2..] } else { &[] };
                let ic = items.len() as f64;
                let dc = if a.is_empty() {
                    0.0
                } else if a.len() == 1 {
                    len - start
                } else {
                    to_integer_or_infinity(vm, &a[1])?.clamp(0.0, len - start)
                };
                if len + ic - dc > MAX_SAFE {
                    return Err(type_error(vm, "array length exceeds 2^53-1".into()));
                }
                let arr = species_create(vm, o, dc)?;
                vm.temp_roots.push(Value::Obj(arr));
                let mut k = 0.0;
                while k < dc {
                    if has_i(vm, o, start + k)? {
                        let v = get_i(vm, o, start + k)?;
                        create_i(vm, arr, k, v)?;
                    }
                    k += 1.0;
                }
                set_len(vm, arr, dc)?;
                if ic < dc {
                    let mut k = start;
                    while k < len - dc {
                        let (from, to) = (k + dc, k + ic);
                        if has_i(vm, o, from)? {
                            let v = get_i(vm, o, from)?;
                            set_i(vm, o, to, v)?;
                        } else {
                            delete_i(vm, o, to)?;
                        }
                        k += 1.0;
                    }
                    let mut k = len;
                    while k > len - dc + ic {
                        delete_i(vm, o, k - 1.0)?;
                        k -= 1.0;
                    }
                } else if ic > dc {
                    let mut k = len - dc;
                    while k > start {
                        let (from, to) = (k + dc - 1.0, k + ic - 1.0);
                        if has_i(vm, o, from)? {
                            let v = get_i(vm, o, from)?;
                            set_i(vm, o, to, v)?;
                        } else {
                            delete_i(vm, o, to)?;
                        }
                        k -= 1.0;
                    }
                }
                for (j, v) in items.iter().enumerate() {
                    set_i(vm, o, start + j as f64, v.clone())?;
                }
                set_len(vm, o, len - dc + ic)?;
                Ok(Value::Obj(arr))
            })
        },
        2,
    );
    method(
        vm,
        ap,
        "toReversed",
        |vm, t, _| {
            let o = this_obj(vm, &t)?;
            rooted(vm, &[Value::Obj(o)], |vm| {
                let len = length_of(vm, o)?;
                let arr = array_create(vm, len)?;
                vm.temp_roots.push(Value::Obj(arr));
                let mut k = 0.0;
                while k < len {
                    let v = get_i(vm, o, len - 1.0 - k)?;
                    create_i(vm, arr, k, v)?;
                    k += 1.0;
                }
                Ok(Value::Obj(arr))
            })
        },
        0,
    );
    method(
        vm,
        ap,
        "toSorted",
        |vm, t, a| {
            let cmp = arg(a, 0);
            if !matches!(cmp, Value::Undefined) && !vm.is_callable(&cmp) {
                return Err(type_error(
                    vm,
                    "The comparison function must be either a function or undefined".into(),
                ));
            }
            let o = this_obj(vm, &t)?;
            rooted(vm, &[Value::Obj(o), cmp.clone()], |vm| {
                let len = length_of(vm, o)?;
                let arr = array_create(vm, len)?;
                vm.temp_roots.push(Value::Obj(arr));
                let sorted = sort_indexed(vm, o, len, &cmp, false)?;
                for (j, v) in sorted.into_iter().enumerate() {
                    create_i(vm, arr, j as f64, v)?;
                }
                Ok(Value::Obj(arr))
            })
        },
        1,
    );
    method(
        vm,
        ap,
        "toSpliced",
        |vm, t, a| {
            let o = this_obj(vm, &t)?;
            rooted(vm, &[Value::Obj(o)], |vm| {
                let len = length_of(vm, o)?;
                let start = rel(vm, &arg(a, 0), len, 0.0)?;
                let items: &[Value] = if a.len() > 2 { &a[2..] } else { &[] };
                let skip = if a.is_empty() {
                    0.0
                } else if a.len() == 1 {
                    len - start
                } else {
                    to_integer_or_infinity(vm, &a[1])?.clamp(0.0, len - start)
                };
                let new_len = len + items.len() as f64 - skip;
                if new_len > MAX_SAFE {
                    return Err(type_error(vm, "array length exceeds 2^53-1".into()));
                }
                let arr = array_create(vm, new_len)?;
                vm.temp_roots.push(Value::Obj(arr));
                let mut i = 0.0;
                while i < start {
                    let v = get_i(vm, o, i)?;
                    create_i(vm, arr, i, v)?;
                    i += 1.0;
                }
                for v in items {
                    create_i(vm, arr, i, v.clone())?;
                    i += 1.0;
                }
                let mut r = start + skip;
                while i < new_len {
                    let v = get_i(vm, o, r)?;
                    create_i(vm, arr, i, v)?;
                    i += 1.0;
                    r += 1.0;
                }
                Ok(Value::Obj(arr))
            })
        },
        2,
    );
    method(
        vm,
        ap,
        "with",
        |vm, t, a| {
            let o = this_obj(vm, &t)?;
            rooted(vm, &[Value::Obj(o)], |vm| {
                let len = length_of(vm, o)?;
                let r = to_integer_or_infinity(vm, &arg(a, 0))?;
                let actual = if r >= 0.0 { r } else { len + r };
                if actual >= len || actual < 0.0 {
                    return Err(vm.error("RangeError", "Invalid index".into()));
                }
                let arr = array_create(vm, len)?;
                vm.temp_roots.push(Value::Obj(arr));
                let mut k = 0.0;
                while k < len {
                    let v = if k == actual {
                        arg(a, 1)
                    } else {
                        get_i(vm, o, k)?
                    };
                    create_i(vm, arr, k, v)?;
                    k += 1.0;
                }
                Ok(Value::Obj(arr))
            })
        },
        2,
    );

    // @@unscopables (23.1.3.41)
    let u = vm.alloc(None, Kind::Ordinary);
    for n in [
        "at",
        "copyWithin",
        "entries",
        "fill",
        "find",
        "findIndex",
        "findLast",
        "findLastIndex",
        "flat",
        "flatMap",
        "includes",
        "keys",
        "toReversed",
        "toSorted",
        "toSpliced",
        "values",
    ] {
        vm.heap
            .get_mut(u)
            .props
            .set(key(n), Value::Bool(true), DEFAULT_FLAGS);
    }
    let k = PKey::Y(vm.wks.unscopables.clone());
    vm.heap
        .get_mut(ap)
        .props
        .define(k, Value::Obj(u), CONFIGURABLE);

    install_iterators(vm);
}

fn has_index_props(vm: &Vm, o: ObjRef) -> bool {
    if let Kind::Array(items) = &vm.heap.get(o).kind {
        if !items.is_empty() {
            return true;
        }
    }
    vm.heap
        .get(o)
        .props
        .keys()
        .any(|(k, _)| matches!(k, PKey::S(s) if array_index(s).is_some()))
}

/// Move elements [from, len) by `delta` (used by shift).
fn move_range(vm: &mut Vm, o: ObjRef, from: f64, len: f64, delta: f64) -> Result<(), Abrupt> {
    let mut k = from;
    while k < len {
        let to = k + delta;
        if has_i(vm, o, k)? {
            let v = get_i(vm, o, k)?;
            set_i(vm, o, to, v)?;
        } else {
            delete_i(vm, o, to)?;
        }
        k += 1.0;
    }
    Ok(())
}

fn join(vm: &mut Vm, o: ObjRef, len: f64, sep: &[u16], locale: bool) -> Result<Value, Abrupt> {
    let mut out: Vec<u16> = vec![];
    let mut k = 0.0;
    while k < len {
        if k > 0.0 {
            out.extend_from_slice(sep);
        }
        let v = get_i(vm, o, k)?;
        if !matches!(v, Value::Undefined | Value::Null) {
            let s = if locale {
                let f = vm.get(&v, &key("toLocaleString"))?;
                let r = vm.call(&f, v.clone(), &[])?;
                vm.to_string(&r)?
            } else {
                vm.to_string(&v)?
            };
            if out.len() + s.len() > vm.limits.max_string_len {
                return Err(vm.error("RangeError", "Invalid string length".into()));
            }
            out.extend_from_slice(&s);
        }
        if out.len() > vm.limits.max_string_len {
            return Err(vm.error("RangeError", "Invalid string length".into()));
        }
        k += 1.0;
    }
    Ok(Value::Str(out.into()))
}

fn install_statics(vm: &mut Vm, ac: ObjRef) {
    vm.define_native(
        ac,
        "isArray",
        |vm, _, a| Ok(Value::Bool(is_array(vm, &arg(a, 0))?)),
        1,
    );
    vm.define_native(
        ac,
        "of",
        |vm, t, a| {
            let n = a.len() as f64;
            let arr = if vm.is_constructor(&t) {
                match vm.construct(&t, &[Value::Num(n)], "Array.of receiver")? {
                    Value::Obj(o) => o,
                    _ => unreachable!(),
                }
            } else {
                array_create(vm, n)?
            };
            rooted(vm, &[Value::Obj(arr)], |vm| {
                for (k, v) in a.iter().enumerate() {
                    create_i(vm, arr, k as f64, v.clone())?;
                }
                set_len(vm, arr, n)?;
                Ok(Value::Obj(arr))
            })
        },
        0,
    );
    vm.define_native(
        ac,
        "from",
        |vm, t, a| {
            let items = arg(a, 0);
            let mapfn = arg(a, 1);
            let this_arg = arg(a, 2);
            let mapping = !matches!(mapfn, Value::Undefined);
            if mapping {
                callable(vm, &mapfn, "Array.from mapper")?;
            }
            if matches!(items, Value::Undefined | Value::Null) {
                return Err(type_error(
                    vm,
                    "Array.from requires an array-like or iterable".into(),
                ));
            }
            let using = get_method(vm, &items, &PKey::Y(vm.wks.iterator.clone()))?;
            rooted(
                vm,
                &[t.clone(), items.clone(), mapfn.clone(), this_arg.clone()],
                |vm| {
                    if let Some(m) = using {
                        let arr = if vm.is_constructor(&t) {
                            match vm.construct(&t, &[], "Array.from receiver")? {
                                Value::Obj(o) => o,
                                _ => unreachable!(),
                            }
                        } else {
                            array_create(vm, 0.0)?
                        };
                        vm.temp_roots.push(Value::Obj(arr));
                        let rec = get_iterator_from_method(vm, &items, &m)?;
                        vm.temp_roots.push(rec.iterator.clone());
                        vm.temp_roots.push(rec.next.clone());
                        let mut k = 0.0;
                        loop {
                            let Some(v) = iterator_step_value(vm, &rec)? else {
                                set_len(vm, arr, k)?;
                                return Ok(Value::Obj(arr));
                            };
                            vm.temp_roots.push(v.clone());
                            let r = (|| {
                                if k >= MAX_SAFE {
                                    return Err(type_error(
                                        vm,
                                        "array length exceeds 2^53-1".into(),
                                    ));
                                }
                                let v = if mapping {
                                    vm.call(&mapfn, this_arg.clone(), &[v, Value::Num(k)])?
                                } else {
                                    v
                                };
                                create_i(vm, arr, k, v)
                            })();
                            if let Err(e) = r {
                                return Err(iterator_close_on_error(vm, &rec, e));
                            }
                            vm.temp_roots.pop();
                            k += 1.0;
                        }
                    }
                    let al = vm.to_object(&items)?;
                    let len = length_of(vm, al)?;
                    let arr = if vm.is_constructor(&t) {
                        match vm.construct(&t, &[Value::Num(len)], "Array.from receiver")? {
                            Value::Obj(o) => o,
                            _ => unreachable!(),
                        }
                    } else {
                        array_create(vm, len)?
                    };
                    vm.temp_roots.push(Value::Obj(arr));
                    let mut k = 0.0;
                    while k < len {
                        let v = get_i(vm, al, k)?;
                        let v = if mapping {
                            vm.call(&mapfn, this_arg.clone(), &[v, Value::Num(k)])?
                        } else {
                            v
                        };
                        create_i(vm, arr, k, v)?;
                        k += 1.0;
                    }
                    set_len(vm, arr, len)?;
                    Ok(Value::Obj(arr))
                },
            )
        },
        1,
    );
    let sp = vm.native("get [Symbol.species]", |_, t, _| Ok(t), 0, false);
    let k = PKey::Y(vm.wks.species.clone());
    vm.define_accessor(ac, k, Value::Obj(sp), true, CONFIGURABLE);
}

// ---------- iterator protocol (7.4) ----------

pub struct IterRecord {
    pub iterator: Value,
    pub next: Value,
}

/// GetMethod (7.3.11).
pub fn get_method(vm: &mut Vm, v: &Value, k: &PKey) -> Result<Option<Value>, Abrupt> {
    let f = vm.get(v, k)?;
    if matches!(f, Value::Undefined | Value::Null) {
        return Ok(None);
    }
    if !vm.is_callable(&f) {
        return Err(type_error(vm, format!("{} is not a function", k.display())));
    }
    Ok(Some(f))
}

pub fn get_iterator_from_method(vm: &mut Vm, v: &Value, m: &Value) -> Result<IterRecord, Abrupt> {
    let it = vm.call(m, v.clone(), &[])?;
    if !matches!(it, Value::Obj(_)) {
        return Err(type_error(
            vm,
            "Result of the Symbol.iterator method is not an object".into(),
        ));
    }
    vm.temp_roots.push(it.clone());
    let next = vm.get(&it, &key("next"));
    vm.temp_roots.pop();
    Ok(IterRecord {
        iterator: it,
        next: next?,
    })
}

/// GetIterator(obj, sync) (7.4.3).
pub fn get_iterator(vm: &mut Vm, v: &Value) -> Result<IterRecord, Abrupt> {
    let Some(m) = get_method(vm, v, &PKey::Y(vm.wks.iterator.clone()))? else {
        let d = crate::inspect(vm, v);
        return Err(type_error(vm, format!("{d} is not iterable")));
    };
    get_iterator_from_method(vm, v, &m)
}

/// IteratorStepValue (7.4.8): Some(value) or None when done.
pub fn iterator_step_value(vm: &mut Vm, rec: &IterRecord) -> Result<Option<Value>, Abrupt> {
    let r = vm.call(&rec.next, rec.iterator.clone(), &[])?;
    if !matches!(r, Value::Obj(_)) {
        return Err(type_error(vm, "Iterator result is not an object".into()));
    }
    vm.temp_roots.push(r.clone());
    let res = (|| {
        let done = vm.get(&r, &key("done"))?;
        if vm.truthy(&done) {
            return Ok(None);
        }
        Ok(Some(vm.get(&r, &key("value"))?))
    })();
    vm.temp_roots.pop();
    res
}

/// IteratorClose (7.4.11) with a throw completion: the original error wins.
pub fn iterator_close_on_error(vm: &mut Vm, rec: &IterRecord, e: Abrupt) -> Abrupt {
    let Abrupt::Throw(v) = &e else {
        return e;
    };
    // The pending exception must survive collections triggered by `return`.
    let base = vm.temp_roots.len();
    vm.temp_roots.push(v.clone());
    vm.temp_roots.push(rec.iterator.clone());
    if let Ok(Some(ret)) = get_method(vm, &rec.iterator, &key("return")) {
        let _ = vm.call(&ret, rec.iterator.clone(), &[]);
    }
    vm.temp_roots.truncate(base);
    e
}

/// IteratorClose (7.4.11) with a normal completion.
pub fn iterator_close(vm: &mut Vm, rec: &IterRecord) -> Result<(), Abrupt> {
    if let Some(ret) = get_method(vm, &rec.iterator, &key("return"))? {
        let r = vm.call(&ret, rec.iterator.clone(), &[])?;
        if !matches!(r, Value::Obj(_)) {
            return Err(type_error(
                vm,
                "iterator.return() did not return an object".into(),
            ));
        }
    }
    Ok(())
}

fn install_iterators(vm: &mut Vm) {
    let ip = vm.intr.iterator_proto;
    let f = vm.native("[Symbol.iterator]", |_, t, _| Ok(t), 0, false);
    let k = PKey::Y(vm.wks.iterator.clone());
    vm.heap.get_mut(ip).props.define(k, Value::Obj(f), HIDDEN);

    let aip = vm.intr.array_iter_proto;
    vm.define_native(
        aip,
        "next",
        |vm, t, _| {
            let (target, index, mode) = match &t {
                Value::Obj(o) => match &vm.heap.get(*o).kind {
                    Kind::Iter {
                        target,
                        index,
                        mode,
                    } if *mode < 3 => (target.clone(), *index, *mode),
                    _ => {
                        return Err(type_error(
                            vm,
                            "next method called on incompatible receiver".into(),
                        ))
                    }
                },
                _ => {
                    return Err(type_error(
                        vm,
                        "next method called on incompatible receiver".into(),
                    ))
                }
            };
            let Value::Obj(it) = t else { unreachable!() };
            let Value::Obj(a) = target else {
                return Ok(iter_result(vm, Value::Undefined, true));
            };
            let len = length_of(vm, a)?;
            if index as f64 >= len {
                if let Kind::Iter { target, .. } = &mut vm.heap.get_mut(it).kind {
                    *target = Value::Undefined;
                }
                return Ok(iter_result(vm, Value::Undefined, true));
            }
            if let Kind::Iter { index: i, .. } = &mut vm.heap.get_mut(it).kind {
                *i = index + 1;
            }
            let idx = index as f64;
            let v = match mode {
                0 => Value::Num(idx),
                1 => get_i(vm, a, idx)?,
                _ => {
                    let e = get_i(vm, a, idx)?;
                    Value::Obj(vm.new_array(vec![Value::Num(idx), e]))
                }
            };
            Ok(iter_result(vm, v, false))
        },
        0,
    );
    let k = PKey::Y(vm.wks.to_string_tag.clone());
    vm.heap
        .get_mut(aip)
        .props
        .define(k, js("Array Iterator"), CONFIGURABLE);

    let sip = vm.intr.string_iter_proto;
    vm.define_native(
        sip,
        "next",
        |vm, t, _| {
            let (target, index) = match &t {
                Value::Obj(o) => match &vm.heap.get(*o).kind {
                    Kind::Iter {
                        target,
                        index,
                        mode: 3,
                    } => (target.clone(), *index as usize),
                    _ => {
                        return Err(type_error(
                            vm,
                            "next method called on incompatible receiver".into(),
                        ))
                    }
                },
                _ => {
                    return Err(type_error(
                        vm,
                        "next method called on incompatible receiver".into(),
                    ))
                }
            };
            let Value::Obj(it) = t else { unreachable!() };
            let Value::Str(s) = target else {
                return Ok(iter_result(vm, Value::Undefined, true));
            };
            if index >= s.len() {
                if let Kind::Iter { target, .. } = &mut vm.heap.get_mut(it).kind {
                    *target = Value::Undefined;
                }
                return Ok(iter_result(vm, Value::Undefined, true));
            }
            let c = s[index];
            let n = if (0xD800..0xDC00).contains(&c)
                && s.get(index + 1)
                    .is_some_and(|d| (0xDC00..0xE000).contains(d))
            {
                2
            } else {
                1
            };
            if let Kind::Iter { index: i, .. } = &mut vm.heap.get_mut(it).kind {
                *i = (index + n) as u64;
            }
            let v = Value::Str(s[index..index + n].to_vec().into());
            Ok(iter_result(vm, v, false))
        },
        0,
    );
    let k = PKey::Y(vm.wks.to_string_tag.clone());
    vm.heap
        .get_mut(sip)
        .props
        .define(k, js("String Iterator"), CONFIGURABLE);

    let sp = vm.intr.string_proto;
    let f = vm.native(
        "[Symbol.iterator]",
        |vm, t, _| {
            if matches!(t, Value::Undefined | Value::Null) {
                return Err(type_error(
                    vm,
                    "String.prototype[Symbol.iterator] called on null or undefined".into(),
                ));
            }
            let s = vm.to_string(&t)?;
            let p = vm.intr.string_iter_proto;
            Ok(Value::Obj(vm.alloc(
                Some(p),
                Kind::Iter {
                    target: Value::Str(s),
                    index: 0,
                    mode: 3,
                },
            )))
        },
        0,
        false,
    );
    let k = PKey::Y(vm.wks.iterator.clone());
    vm.heap.get_mut(sp).props.define(k, Value::Obj(f), HIDDEN);
}
