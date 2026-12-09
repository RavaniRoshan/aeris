//! Async iteration (ECMA-262 27.1.4-27.1.6, 27.4, 27.6): %AsyncIteratorPrototype%,
//! %AsyncFromSyncIteratorPrototype%, AsyncGenerator objects and their request queue, and
//! GetIterator(obj, async).
//!
//! An async generator is a `Kind::Generator` with `async_gen: true`. Its suspended frame is
//! driven by `ag_run`: `Resumed::Await` registers promise reactions, `Resumed::Yield` performs
//! AsyncGeneratorYield (completing the head request), completion drains the queue.
use crate::builtins_array::{get_method, iter_result, IterRecord};
use crate::builtins_promise::{
    create_resolving_functions, native_closure, new_promise, perform_then, promise_resolve,
};
use crate::vm::*;

fn arg(a: &[Value], i: usize) -> Value {
    a.get(i).cloned().unwrap_or(Value::Undefined)
}

fn type_error(vm: &mut Vm, m: &str) -> Value {
    match vm.error("TypeError", m.into()) {
        Abrupt::Throw(v) => v,
        Abrupt::Terminate(_) => Value::Undefined,
    }
}

fn promise_ctor(vm: &Vm) -> Value {
    vm.promise_ctor.map(Value::Obj).unwrap_or(Value::Undefined)
}

/// A fresh %Promise% capability: (promise, resolve, reject).
fn capability(vm: &mut Vm) -> (ObjRef, Value, Value) {
    let p = new_promise(vm);
    vm.temp_roots.push(Value::Obj(p));
    let (res, rej) = create_resolving_functions(vm, p);
    vm.temp_roots.pop();
    (p, res, rej)
}

fn callee_slots(vm: &Vm) -> Vec<Value> {
    match vm.native_callee.map(|c| &vm.heap.get(c).kind) {
        Some(Kind::NativeClosure { slots, .. }) => slots.clone(),
        _ => vec![],
    }
}

// ---------- GetIterator(obj, async) ----------

/// GetIterator(obj, async) (7.4.3) including CreateAsyncFromSyncIterator (27.1.6.1).
pub fn get_async_iterator(vm: &mut Vm, v: &Value) -> Result<IterRecord, Abrupt> {
    let k = PKey::Y(vm.wks.async_iterator.clone());
    if let Some(m) = get_method(vm, v, &k)? {
        let it = vm.call(&m, v.clone(), &[])?;
        if !matches!(it, Value::Obj(_)) {
            throw!(
                vm,
                TypeError,
                "Result of the Symbol.asyncIterator method is not an object"
            );
        }
        vm.temp_roots.push(it.clone());
        let next = vm.get(&it, &key("next"));
        vm.temp_roots.pop();
        return Ok(IterRecord {
            iterator: it,
            next: next?,
        });
    }
    let sk = PKey::Y(vm.wks.iterator.clone());
    let Some(sm) = get_method(vm, v, &sk)? else {
        let d = crate::inspect(vm, v);
        throw!(vm, TypeError, "{d} is not async iterable");
    };
    let rec = crate::builtins_array::get_iterator_from_method(vm, v, &sm)?;
    let proto = vm.async_from_sync_proto;
    let o = vm.alloc(
        proto,
        Kind::IterRec {
            iter: rec.iterator,
            next: rec.next,
            done: false,
            value: Value::Undefined,
        },
    );
    vm.temp_roots.push(Value::Obj(o));
    let next = vm.get(&Value::Obj(o), &key("next"));
    vm.temp_roots.pop();
    Ok(IterRecord {
        iterator: Value::Obj(o),
        next: next?,
    })
}

// ---------- %AsyncFromSyncIteratorPrototype% ----------

fn sync_record(vm: &Vm, t: &Value) -> Option<IterRecord> {
    match t {
        Value::Obj(o) => match &vm.heap.get(*o).kind {
            Kind::IterRec { iter, next, .. } => Some(IterRecord {
                iterator: iter.clone(),
                next: next.clone(),
            }),
            _ => None,
        },
        _ => None,
    }
}

/// AsyncFromSyncIteratorContinuation (27.1.6.4).
fn from_sync_continuation(
    vm: &mut Vm,
    result: Value,
    cap: (ObjRef, Value, Value),
    rec: &IterRecord,
    close_on_rejection: bool,
) -> Result<Value, Abrupt> {
    let (p, _res, rej) = cap.clone();
    let reject = |vm: &mut Vm, e: Value| -> Result<Value, Abrupt> {
        vm.call(&rej, Value::Undefined, &[e])?;
        Ok(Value::Obj(p))
    };
    let done = match vm.get(&result, &key("done")) {
        Ok(d) => vm.truthy(&d),
        Err(Abrupt::Throw(e)) => return reject(vm, e),
        Err(t) => return Err(t),
    };
    let value = match vm.get(&result, &key("value")) {
        Ok(v) => v,
        Err(Abrupt::Throw(e)) => return reject(vm, e),
        Err(t) => return Err(t),
    };
    let pc = promise_ctor(vm);
    let wrapper = match promise_resolve(vm, &pc, value) {
        Ok(Value::Obj(w)) => w,
        Ok(_) => unreachable!(),
        Err(Abrupt::Throw(e)) => {
            let e = if !done && close_on_rejection {
                match crate::builtins_array::iterator_close_on_error(vm, rec, Abrupt::Throw(e)) {
                    Abrupt::Throw(e) => e,
                    t => return Err(t),
                }
            } else {
                e
            };
            return reject(vm, e);
        }
        Err(t) => return Err(t),
    };
    vm.temp_roots.push(Value::Obj(wrapper));
    let on_ful = native_closure(
        vm,
        "",
        |vm, _, a| {
            let s = callee_slots(vm);
            let done = matches!(s.first(), Some(Value::Bool(true)));
            Ok(iter_result(vm, arg(a, 0), done))
        },
        1,
        vec![Value::Bool(done)],
    );
    vm.temp_roots.push(Value::Obj(on_ful));
    let on_rej = if done || !close_on_rejection {
        Value::Undefined
    } else {
        Value::Obj(native_closure(
            vm,
            "",
            |vm, _, a| {
                let s = callee_slots(vm);
                let rec = IterRecord {
                    iterator: s[0].clone(),
                    next: s[1].clone(),
                };
                Err(crate::builtins_array::iterator_close_on_error(
                    vm,
                    &rec,
                    Abrupt::Throw(arg(a, 0)),
                ))
            },
            1,
            vec![rec.iterator.clone(), rec.next.clone()],
        ))
    };
    let capability = Capability {
        promise: Value::Obj(cap.0),
        resolve: cap.1,
        reject: cap.2,
    };
    perform_then(vm, wrapper, Value::Obj(on_ful), on_rej, Some(capability));
    vm.temp_roots.truncate(vm.temp_roots.len() - 2);
    Ok(Value::Obj(p))
}

/// next/return/throw of %AsyncFromSyncIteratorPrototype% (27.1.6.2). which: 0 next, 1 return,
/// 2 throw.
fn from_sync_method(vm: &mut Vm, t: Value, a: &[Value], which: u8) -> Result<Value, Abrupt> {
    let cap = capability(vm);
    let (p, res, rej) = cap.clone();
    let base = vm.temp_roots.len();
    vm.temp_roots
        .extend([Value::Obj(p), res.clone(), rej.clone(), t.clone()]);
    let r = (|| {
        let Some(rec) = sync_record(vm, &t) else {
            let e = type_error(vm, "not an Async-from-Sync Iterator");
            vm.call(&rej, Value::Undefined, &[e])?;
            return Ok(Value::Obj(p));
        };
        let reject = |vm: &mut Vm, e: Value| -> Result<Value, Abrupt> {
            vm.call(&rej, Value::Undefined, &[e])?;
            Ok(Value::Obj(p))
        };
        let result = match which {
            0 => vm.call(&rec.next, rec.iterator.clone(), a),
            _ => {
                let name = if which == 1 { "return" } else { "throw" };
                let m = match get_method(vm, &rec.iterator, &key(name)) {
                    Ok(m) => m,
                    Err(Abrupt::Throw(e)) => return reject(vm, e),
                    Err(t) => return Err(t),
                };
                match m {
                    None if which == 1 => {
                        let r = iter_result(vm, arg(a, 0), true);
                        vm.call(&res, Value::Undefined, &[r])?;
                        return Ok(Value::Obj(p));
                    }
                    None => {
                        // No `throw`: close the sync iterator, then reject with a TypeError.
                        if let Err(e) = crate::builtins_array::iterator_close(vm, &rec) {
                            match e {
                                Abrupt::Throw(e) => return reject(vm, e),
                                t => return Err(t),
                            }
                        }
                        let e = type_error(vm, "The iterator does not provide a 'throw' method");
                        return reject(vm, e);
                    }
                    Some(f) => vm.call(&f, rec.iterator.clone(), a),
                }
            }
        };
        let result = match result {
            Ok(r) => r,
            Err(Abrupt::Throw(e)) => return reject(vm, e),
            Err(t) => return Err(t),
        };
        if !matches!(result, Value::Obj(_)) {
            let e = type_error(vm, "iterator result is not an object");
            return reject(vm, e);
        }
        vm.temp_roots.push(result.clone());
        from_sync_continuation(vm, result, cap, &rec, which != 1)
    })();
    vm.temp_roots.truncate(base);
    r
}

// ---------- AsyncGenerator request queue ----------

const REQ: usize = 5;

fn ag_slots(vm: &mut Vm, g: ObjRef) -> &mut Vec<Value> {
    match &mut vm.heap.get_mut(g).kind {
        Kind::Generator { async_slots, .. } => async_slots,
        _ => unreachable!("not an async generator"),
    }
}

fn ag_status(vm: &Vm, g: ObjRef) -> GenStatus {
    match &vm.heap.get(g).kind {
        Kind::Generator { status, .. } => *status,
        _ => unreachable!(),
    }
}

fn ag_set_status(vm: &mut Vm, g: ObjRef, s: GenStatus) {
    if let Kind::Generator { status, saved, .. } = &mut vm.heap.get_mut(g).kind {
        *status = s;
        if s == GenStatus::Completed {
            *saved = None;
        }
    }
}

fn ag_front(vm: &mut Vm, g: ObjRef) -> Option<(u8, Value)> {
    let q = ag_slots(vm, g);
    if q.len() < REQ {
        return None;
    }
    let mode = match q[0] {
        Value::Num(n) => n as u8,
        _ => 0,
    };
    Some((mode, q[1].clone()))
}

/// AsyncGeneratorCompleteStep (27.6.3.4): settle the head request.
fn ag_complete_step(
    vm: &mut Vm,
    g: ObjRef,
    r: Result<Value, Value>,
    done: bool,
) -> Result<(), Abrupt> {
    let req: Vec<Value> = ag_slots(vm, g).drain(..REQ).collect();
    let base = vm.temp_roots.len();
    vm.temp_roots.extend(req.iter().cloned());
    let out = match r {
        Err(e) => vm.call(&req[4], Value::Undefined, &[e]),
        Ok(v) => {
            let ir = iter_result(vm, v, done);
            vm.call(&req[3], Value::Undefined, &[ir])
        }
    };
    vm.temp_roots.truncate(base);
    out.map(|_| ())
}

/// AsyncGeneratorDrainQueue (27.6.3.10).
fn ag_drain_queue(vm: &mut Vm, g: ObjRef) -> Result<(), Abrupt> {
    loop {
        let Some((mode, v)) = ag_front(vm, g) else {
            ag_set_status(vm, g, GenStatus::Completed);
            return Ok(());
        };
        match mode {
            2 => return ag_await_return(vm, g),
            1 => ag_complete_step(vm, g, Err(v), true)?,
            _ => ag_complete_step(vm, g, Ok(Value::Undefined), true)?,
        }
    }
}

/// AsyncGeneratorAwaitReturn (27.6.3.9).
fn ag_await_return(vm: &mut Vm, g: ObjRef) -> Result<(), Abrupt> {
    let (_, v) = ag_front(vm, g).expect("queue has a return request");
    let pc = promise_ctor(vm);
    let p = match promise_resolve(vm, &pc, v) {
        Ok(Value::Obj(p)) => p,
        Ok(_) => unreachable!(),
        Err(Abrupt::Throw(e)) => {
            ag_complete_step(vm, g, Err(e), true)?;
            return ag_drain_queue(vm, g);
        }
        Err(t) => return Err(t),
    };
    vm.temp_roots.push(Value::Obj(p));
    let mk = |vm: &mut Vm, rejected: bool| {
        native_closure(
            vm,
            "",
            |vm, _, a| {
                let s = callee_slots(vm);
                let Value::Obj(g) = s[0] else { unreachable!() };
                let r = if matches!(s[1], Value::Bool(true)) {
                    Err(arg(a, 0))
                } else {
                    Ok(arg(a, 0))
                };
                ag_complete_step(vm, g, r, true)?;
                ag_drain_queue(vm, g)?;
                Ok(Value::Undefined)
            },
            1,
            vec![Value::Obj(g), Value::Bool(rejected)],
        )
    };
    let on_ful = mk(vm, false);
    vm.temp_roots.push(Value::Obj(on_ful));
    let on_rej = mk(vm, true);
    perform_then(vm, p, Value::Obj(on_ful), Value::Obj(on_rej), None);
    vm.temp_roots.truncate(vm.temp_roots.len() - 2);
    Ok(())
}

/// Await `v` on behalf of the suspended generator frame, resuming with (value, ful_mode) when
/// it fulfils and (reason, throw) when it rejects. The generator counts as executing meanwhile.
fn ag_await(vm: &mut Vm, g: ObjRef, v: Value, ful_mode: u8) -> Result<(), Abrupt> {
    ag_set_status(vm, g, GenStatus::Executing);
    let pc = promise_ctor(vm);
    let p = match promise_resolve(vm, &pc, v) {
        Ok(Value::Obj(p)) => p,
        Ok(_) => unreachable!(),
        Err(Abrupt::Throw(e)) => {
            ag_set_status(vm, g, GenStatus::SuspendedYield);
            return ag_run(vm, g, e, 1);
        }
        Err(t) => return Err(t),
    };
    vm.temp_roots.push(Value::Obj(p));
    let mk = |vm: &mut Vm, mode: u8| {
        native_closure(
            vm,
            "",
            |vm, _, a| {
                let s = callee_slots(vm);
                let Value::Obj(g) = s[0] else { unreachable!() };
                let mode = match s[1] {
                    Value::Num(n) => n as u8,
                    _ => 0,
                };
                ag_set_status(vm, g, GenStatus::SuspendedYield);
                ag_run(vm, g, arg(a, 0), mode)?;
                Ok(Value::Undefined)
            },
            1,
            vec![Value::Obj(g), Value::Num(mode as f64)],
        )
    };
    let on_ful = mk(vm, ful_mode);
    vm.temp_roots.push(Value::Obj(on_ful));
    let on_rej = mk(vm, 1);
    perform_then(vm, p, Value::Obj(on_ful), Value::Obj(on_rej), None);
    vm.temp_roots.truncate(vm.temp_roots.len() - 2);
    Ok(())
}

/// AsyncGeneratorResume with AsyncGeneratorUnwrapYieldResumption: a return completion first
/// awaits its value.
fn ag_resume(vm: &mut Vm, g: ObjRef, v: Value, mode: u8) -> Result<(), Abrupt> {
    if mode == 2 && ag_status(vm, g) == GenStatus::SuspendedYield {
        return ag_await(vm, g, v, 2);
    }
    ag_run(vm, g, v, mode)
}

/// Run the generator frame until it awaits, yields with an empty queue, or completes.
fn ag_run(vm: &mut Vm, g: ObjRef, mut v: Value, mut mode: u8) -> Result<(), Abrupt> {
    let base = vm.temp_roots.len();
    vm.temp_roots.push(Value::Obj(g));
    let r = (|| loop {
        match vm.resume_frame(g, v, mode) {
            Ok(Resumed::Await(x)) => return ag_await(vm, g, x, 0),
            Ok(Resumed::Yield(x, _)) => {
                // AsyncGeneratorYield (27.6.3.8).
                ag_complete_step(vm, g, Ok(x), false)?;
                match ag_front(vm, g) {
                    None => return Ok(()),
                    Some((2, val)) => return ag_await(vm, g, val, 2),
                    Some((m, val)) => {
                        v = val;
                        mode = m;
                    }
                }
            }
            Ok(Resumed::Return(x)) => {
                ag_set_status(vm, g, GenStatus::DrainingQueue);
                ag_complete_step(vm, g, Ok(x), true)?;
                return ag_drain_queue(vm, g);
            }
            Err(Abrupt::Throw(e)) => {
                ag_set_status(vm, g, GenStatus::DrainingQueue);
                ag_complete_step(vm, g, Err(e), true)?;
                return ag_drain_queue(vm, g);
            }
            Err(t) => return Err(t),
        }
    })();
    vm.temp_roots.truncate(base);
    r
}

fn is_async_gen(vm: &Vm, t: &Value) -> Option<ObjRef> {
    match t {
        Value::Obj(o) => match vm.heap.get(*o).kind {
            Kind::Generator {
                async_gen: true, ..
            } => Some(*o),
            _ => None,
        },
        _ => None,
    }
}

/// %AsyncGeneratorPrototype%.next/return/throw (27.6.1.2-4). mode: 0 next, 1 throw, 2 return.
fn ag_method(vm: &mut Vm, t: Value, a: &[Value], mode: u8) -> Result<Value, Abrupt> {
    let (p, res, rej) = capability(vm);
    let base = vm.temp_roots.len();
    vm.temp_roots
        .extend([Value::Obj(p), res.clone(), rej.clone()]);
    let r = (|| {
        let Some(g) = is_async_gen(vm, &t) else {
            let e = type_error(vm, "AsyncGenerator method called on incompatible receiver");
            vm.call(&rej, Value::Undefined, &[e])?;
            return Ok(());
        };
        let v = arg(a, 0);
        let mut state = ag_status(vm, g);
        if mode == 1 && state == GenStatus::SuspendedStart {
            ag_set_status(vm, g, GenStatus::Completed);
            state = GenStatus::Completed;
        }
        if state == GenStatus::Completed && mode != 2 {
            if mode == 1 {
                vm.call(&rej, Value::Undefined, &[v])?;
            } else {
                let r = iter_result(vm, Value::Undefined, true);
                vm.call(&res, Value::Undefined, &[r])?;
            }
            return Ok(());
        }
        ag_slots(vm, g).extend([
            Value::Num(mode as f64),
            v.clone(),
            Value::Obj(p),
            res.clone(),
            rej.clone(),
        ]);
        match state {
            GenStatus::SuspendedStart | GenStatus::Completed if mode == 2 => {
                ag_set_status(vm, g, GenStatus::DrainingQueue);
                ag_await_return(vm, g)
            }
            GenStatus::SuspendedStart | GenStatus::SuspendedYield => ag_resume(vm, g, v, mode),
            _ => Ok(()),
        }
    })();
    vm.temp_roots.truncate(base);
    r?;
    Ok(Value::Obj(p))
}

pub fn install(vm: &mut Vm) {
    let op = vm.intr.object_proto;
    let fp = vm.intr.function_proto;
    let tag = PKey::Y(vm.wks.to_string_tag.clone());

    // %AsyncIteratorPrototype%
    let aip = vm.alloc(Some(op), Kind::Ordinary);
    vm.host_roots.push(aip);
    vm.async_iterator_proto = Some(aip);
    let f = vm.native("[Symbol.asyncIterator]", |_, t, _| Ok(t), 0, false);
    let k = PKey::Y(vm.wks.async_iterator.clone());
    vm.heap.get_mut(aip).props.define(k, Value::Obj(f), HIDDEN);

    // %AsyncFromSyncIteratorPrototype%
    let afs = vm.alloc(Some(aip), Kind::Ordinary);
    vm.host_roots.push(afs);
    vm.async_from_sync_proto = Some(afs);
    vm.define_native(afs, "next", |vm, t, a| from_sync_method(vm, t, a, 0), 1);
    vm.define_native(afs, "return", |vm, t, a| from_sync_method(vm, t, a, 1), 1);
    vm.define_native(afs, "throw", |vm, t, a| from_sync_method(vm, t, a, 2), 1);

    // %AsyncGeneratorPrototype% and %AsyncGeneratorFunction.prototype%
    let agp = vm.alloc(Some(aip), Kind::Ordinary);
    vm.host_roots.push(agp);
    vm.async_generator_proto = Some(agp);
    let agfp = vm.alloc(Some(fp), Kind::Ordinary);
    vm.host_roots.push(agfp);
    vm.async_generator_function_proto = Some(agfp);
    let h = vm.heap.get_mut(agfp);
    h.props
        .define(key("prototype"), Value::Obj(agp), CONFIGURABLE);
    h.props
        .define(tag.clone(), js("AsyncGeneratorFunction"), CONFIGURABLE);
    let h = vm.heap.get_mut(agp);
    h.props
        .define(key("constructor"), Value::Obj(agfp), CONFIGURABLE);
    h.props.define(tag, js("AsyncGenerator"), CONFIGURABLE);
    vm.define_native(agp, "next", |vm, t, a| ag_method(vm, t, a, 0), 1);
    vm.define_native(agp, "return", |vm, t, a| ag_method(vm, t, a, 2), 1);
    vm.define_native(agp, "throw", |vm, t, a| ag_method(vm, t, a, 1), 1);
}
