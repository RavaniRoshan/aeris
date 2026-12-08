//! Promise (ECMA-262 27.2), the job queue (9.5) and async function driving (27.7).
use crate::builtins_array::{get_iterator, iterator_close_on_error, iterator_step_value, rooted};
use crate::vm::*;

fn arg(a: &[Value], i: usize) -> Value {
    a.get(i).cloned().unwrap_or(Value::Undefined)
}

fn type_error(vm: &mut Vm, m: &str) -> Abrupt {
    vm.error("TypeError", m.into())
}

/// A built-in function object with internal slots.
pub fn native_closure(
    vm: &mut Vm,
    name: &'static str,
    f: NativeFn,
    arity: u32,
    slots: Vec<Value>,
) -> ObjRef {
    let p = vm.intr.function_proto;
    let o = vm.alloc(Some(p), Kind::NativeClosure { f, name, slots });
    let h = vm.heap.get_mut(o);
    h.props
        .set(key("length"), Value::Num(arity as f64), CONFIGURABLE);
    h.props.set(key("name"), js(name), CONFIGURABLE);
    o
}

fn slots_of(vm: &Vm) -> Vec<Value> {
    match vm.native_callee.map(|c| &vm.heap.get(c).kind) {
        Some(Kind::NativeClosure { slots, .. }) => slots.clone(),
        _ => vec![],
    }
}

fn set_slot(vm: &mut Vm, f: ObjRef, i: usize, v: Value) {
    if let Kind::NativeClosure { slots, .. } = &mut vm.heap.get_mut(f).kind {
        slots[i] = v;
    }
}

/// Mutable boolean / number cell shared between closures (never exposed to scripts).
fn cell(vm: &mut Vm, v: Value) -> Value {
    Value::Obj(vm.alloc(None, Kind::Primitive(v)))
}

fn cell_get(vm: &Vm, c: &Value) -> Value {
    match c {
        Value::Obj(o) => match &vm.heap.get(*o).kind {
            Kind::Primitive(v) => v.clone(),
            _ => Value::Undefined,
        },
        _ => Value::Undefined,
    }
}

fn cell_set(vm: &mut Vm, c: &Value, v: Value) {
    if let Value::Obj(o) = c {
        vm.heap.get_mut(*o).kind = Kind::Primitive(v);
    }
}

pub fn is_promise(vm: &Vm, v: &Value) -> bool {
    matches!(v, Value::Obj(o) if matches!(vm.heap.get(*o).kind, Kind::Promise(_)))
}

fn promise_ctor(vm: &Vm) -> Value {
    Value::Obj(vm.promise_ctor.expect("Promise installed"))
}

/// A fresh pending promise with %Promise.prototype%.
pub fn new_promise(vm: &mut Vm) -> ObjRef {
    let p = vm.promise_proto;
    vm.alloc(p, Kind::Promise(Box::new(pending_state())))
}

fn pending_state() -> PromiseState {
    PromiseState {
        status: PromiseStatus::Pending,
        result: Value::Undefined,
        fulfill_reactions: vec![],
        reject_reactions: vec![],
        handled: false,
    }
}

/// CreateResolvingFunctions (27.2.1.3).
pub fn create_resolving_functions(vm: &mut Vm, promise: ObjRef) -> (Value, Value) {
    let flag = cell(vm, Value::Bool(false));
    let slots = vec![Value::Obj(promise), flag];
    let res = native_closure(vm, "", resolve_fn, 1, slots.clone());
    vm.temp_roots.push(Value::Obj(res));
    let rej = native_closure(vm, "", reject_fn, 1, slots);
    vm.temp_roots.pop();
    (Value::Obj(res), Value::Obj(rej))
}

fn resolve_fn(vm: &mut Vm, _t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let s = slots_of(vm);
    let Value::Obj(promise) = s[0] else {
        unreachable!()
    };
    if cell_get(vm, &s[1]) == Value::Bool(true) {
        return Ok(Value::Undefined);
    }
    cell_set(vm, &s[1], Value::Bool(true));
    resolve_promise(vm, promise, arg(a, 0))?;
    Ok(Value::Undefined)
}

fn reject_fn(vm: &mut Vm, _t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let s = slots_of(vm);
    let Value::Obj(promise) = s[0] else {
        unreachable!()
    };
    if cell_get(vm, &s[1]) == Value::Bool(true) {
        return Ok(Value::Undefined);
    }
    cell_set(vm, &s[1], Value::Bool(true));
    reject_promise(vm, promise, arg(a, 0));
    Ok(Value::Undefined)
}

/// Promise Resolve Functions steps 7-16 (resolution with thenable detection).
fn resolve_promise(vm: &mut Vm, promise: ObjRef, resolution: Value) -> Result<(), Abrupt> {
    if resolution == Value::Obj(promise) {
        let e = vm.error("TypeError", "Chaining cycle detected for promise".into());
        let Abrupt::Throw(e) = e else { unreachable!() };
        reject_promise(vm, promise, e);
        return Ok(());
    }
    if !matches!(resolution, Value::Obj(_)) {
        fulfill_promise(vm, promise, resolution);
        return Ok(());
    }
    let then = match vm.get(&resolution, &key("then")) {
        Ok(t) => t,
        Err(Abrupt::Throw(e)) => {
            reject_promise(vm, promise, e);
            return Ok(());
        }
        Err(t) => return Err(t),
    };
    if !vm.is_callable(&then) {
        fulfill_promise(vm, promise, resolution);
        return Ok(());
    }
    vm.jobs.push_back(Job::ResolveThenable {
        promise,
        thenable: resolution,
        then,
    });
    Ok(())
}

fn settle(vm: &mut Vm, promise: ObjRef, value: Value, rejected: bool) {
    let reactions = match &mut vm.heap.get_mut(promise).kind {
        Kind::Promise(p) if p.status == PromiseStatus::Pending => {
            p.status = if rejected {
                PromiseStatus::Rejected
            } else {
                PromiseStatus::Fulfilled
            };
            p.result = value.clone();
            let f = std::mem::take(&mut p.fulfill_reactions);
            let r = std::mem::take(&mut p.reject_reactions);
            if rejected {
                r
            } else {
                f
            }
        }
        _ => return,
    };
    for r in reactions {
        vm.jobs.push_back(Job::Reaction(r, value.clone()));
    }
}

pub fn fulfill_promise(vm: &mut Vm, promise: ObjRef, value: Value) {
    settle(vm, promise, value, false);
}

pub fn reject_promise(vm: &mut Vm, promise: ObjRef, reason: Value) {
    settle(vm, promise, reason, true);
}

/// PerformPromiseThen (27.2.5.4.1).
pub fn perform_then(
    vm: &mut Vm,
    promise: ObjRef,
    on_ful: Value,
    on_rej: Value,
    cap: Option<Capability>,
) {
    let on_ful = if vm.is_callable(&on_ful) {
        on_ful
    } else {
        Value::Undefined
    };
    let on_rej = if vm.is_callable(&on_rej) {
        on_rej
    } else {
        Value::Undefined
    };
    let fr = Reaction {
        capability: cap.clone(),
        reject: false,
        handler: on_ful,
    };
    let rr = Reaction {
        capability: cap,
        reject: true,
        handler: on_rej,
    };
    let Kind::Promise(p) = &mut vm.heap.get_mut(promise).kind else {
        unreachable!()
    };
    p.handled = true;
    match p.status {
        PromiseStatus::Pending => {
            p.fulfill_reactions.push(fr);
            p.reject_reactions.push(rr);
        }
        PromiseStatus::Fulfilled => {
            let v = p.result.clone();
            vm.jobs.push_back(Job::Reaction(fr, v));
        }
        PromiseStatus::Rejected => {
            let v = p.result.clone();
            vm.jobs.push_back(Job::Reaction(rr, v));
        }
    }
}

/// NewPromiseCapability (27.2.1.5).
pub fn new_capability(vm: &mut Vm, c: &Value) -> Result<Capability, Abrupt> {
    if *c == promise_ctor(vm) {
        let p = new_promise(vm);
        vm.temp_roots.push(Value::Obj(p));
        let (resolve, reject) = create_resolving_functions(vm, p);
        vm.temp_roots.pop();
        return Ok(Capability {
            promise: Value::Obj(p),
            resolve,
            reject,
        });
    }
    if !vm.is_constructor(c) {
        return Err(type_error(
            vm,
            "Promise capability constructor is not a constructor",
        ));
    }
    let exec = native_closure(
        vm,
        "",
        |vm, _, a| {
            let me = vm.native_callee.unwrap();
            let s = slots_of(vm);
            if s[0] != Value::Undefined || s[1] != Value::Undefined {
                return Err(type_error(vm, "Promise executor has already been invoked"));
            }
            set_slot(vm, me, 0, arg(a, 0));
            set_slot(vm, me, 1, arg(a, 1));
            Ok(Value::Undefined)
        },
        2,
        vec![Value::Undefined, Value::Undefined],
    );
    rooted(vm, &[Value::Obj(exec)], |vm| {
        let promise = vm.construct(c, &[Value::Obj(exec)], "Promise capability constructor")?;
        let s = match &vm.heap.get(exec).kind {
            Kind::NativeClosure { slots, .. } => slots.clone(),
            _ => unreachable!(),
        };
        if !vm.is_callable(&s[0]) || !vm.is_callable(&s[1]) {
            return Err(type_error(
                vm,
                "Promise resolve or reject function is not callable",
            ));
        }
        Ok(Capability {
            promise,
            resolve: s[0].clone(),
            reject: s[1].clone(),
        })
    })
}

/// PromiseResolve (27.2.4.7.1).
pub fn promise_resolve(vm: &mut Vm, c: &Value, x: Value) -> Result<Value, Abrupt> {
    if is_promise(vm, &x) {
        let xc = vm.get(&x, &key("constructor"))?;
        if xc == *c {
            return Ok(x);
        }
    }
    let cap = new_capability(vm, c)?;
    rooted(
        vm,
        &[
            cap.promise.clone(),
            cap.resolve.clone(),
            cap.reject.clone(),
            x.clone(),
        ],
        |vm| {
            vm.call(&cap.resolve, Value::Undefined, &[x])?;
            Ok(cap.promise.clone())
        },
    )
}

/// Run queued jobs until the queue is empty (HostEnqueuePromiseJob consumer). An exception
/// from a host callback job is returned; the remaining jobs stay queued for the next call.
pub fn run_jobs(vm: &mut Vm) -> Result<(), Abrupt> {
    while let Some(job) = vm.jobs.pop_front() {
        vm.clear_kept_objects();
        match job {
            Job::Cleanup(f, held) => {
                vm.temp_roots.push(f.clone());
                vm.temp_roots.push(held.clone());
                let r = vm.call(&f, Value::Undefined, &[held]);
                vm.temp_roots.truncate(vm.temp_roots.len() - 2);
                r?;
            }
            Job::Callback(f) => {
                vm.temp_roots.push(f.clone());
                let r = vm.call(&f, Value::Undefined, &[]);
                vm.temp_roots.pop();
                r?;
            }
            Job::Reaction(r, arg) => reaction_job(vm, r, arg)?,
            Job::ResolveThenable {
                promise,
                thenable,
                then,
            } => {
                let roots = [Value::Obj(promise), thenable.clone(), then.clone()];
                rooted(vm, &roots, |vm| {
                    let (res, rej) = create_resolving_functions(vm, promise);
                    vm.temp_roots.push(res.clone());
                    vm.temp_roots.push(rej.clone());
                    match vm.call(&then, thenable, &[res, rej.clone()]) {
                        Ok(_) => Ok(()),
                        Err(Abrupt::Throw(e)) => vm.call(&rej, Value::Undefined, &[e]).map(|_| ()),
                        Err(t) => Err(t),
                    }
                })?;
            }
        }
    }
    Ok(())
}

/// NewPromiseReactionJob (27.2.2.1).
fn reaction_job(vm: &mut Vm, r: Reaction, argument: Value) -> Result<(), Abrupt> {
    let mut roots = vec![r.handler.clone(), argument.clone()];
    if let Some(c) = &r.capability {
        roots.extend([c.promise.clone(), c.resolve.clone(), c.reject.clone()]);
    }
    rooted(vm, &roots, |vm| {
        let result = if matches!(r.handler, Value::Undefined) {
            if r.reject {
                Err(Abrupt::Throw(argument))
            } else {
                Ok(argument)
            }
        } else {
            vm.call(&r.handler, Value::Undefined, &[argument])
        };
        let Some(cap) = r.capability else {
            return match result {
                Err(t @ Abrupt::Terminate(_)) => Err(t),
                _ => Ok(()),
            };
        };
        match result {
            Ok(v) => vm.call(&cap.resolve, Value::Undefined, &[v]).map(|_| ()),
            Err(Abrupt::Throw(e)) => vm.call(&cap.reject, Value::Undefined, &[e]).map(|_| ()),
            Err(t) => Err(t),
        }
    })
}

/// SpeciesConstructor (7.3.22).
pub fn species_constructor(vm: &mut Vm, o: &Value, default: Value) -> Result<Value, Abrupt> {
    let c = vm.get(o, &key("constructor"))?;
    if matches!(c, Value::Undefined) {
        return Ok(default);
    }
    if !matches!(c, Value::Obj(_)) {
        return Err(type_error(vm, "object.constructor is not an object"));
    }
    let s = vm.get(&c, &PKey::Y(vm.wks.species.clone()))?;
    if matches!(s, Value::Undefined | Value::Null) {
        return Ok(default);
    }
    if vm.is_constructor(&s) {
        return Ok(s);
    }
    Err(type_error(
        vm,
        "object.constructor[Symbol.species] is not a constructor",
    ))
}

// ---------- async functions ----------

/// AsyncFunctionStart: create the result promise and run the body to its first await.
pub fn async_function_start(vm: &mut Vm, g: ObjRef) -> Result<Value, Abrupt> {
    let p = new_promise(vm);
    vm.temp_roots.push(Value::Obj(p));
    let (res, rej) = create_resolving_functions(vm, p);
    if let Kind::Generator { async_slots, .. } = &mut vm.heap.get_mut(g).kind {
        *async_slots = vec![Value::Obj(p), res, rej];
    }
    vm.temp_roots.pop();
    async_step(vm, g, Value::Undefined, 0)?;
    Ok(Value::Obj(p))
}

/// Resume an async function and handle how it stops (Await / completion).
pub fn async_step(vm: &mut Vm, g: ObjRef, mut value: Value, mut mode: u8) -> Result<(), Abrupt> {
    loop {
        let slots = match &vm.heap.get(g).kind {
            Kind::Generator { async_slots, .. } => async_slots.clone(),
            _ => unreachable!(),
        };
        match vm.resume_frame(g, value, mode) {
            Ok(Resumed::Await(v)) => {
                let pc = promise_ctor(vm);
                match promise_resolve(vm, &pc, v) {
                    Ok(Value::Obj(p)) => {
                        vm.temp_roots.push(Value::Obj(p));
                        let on_ful = native_closure(
                            vm,
                            "",
                            |vm, _, a| await_continue(vm, a, 0),
                            1,
                            vec![Value::Obj(g)],
                        );
                        vm.temp_roots.push(Value::Obj(on_ful));
                        let on_rej = native_closure(
                            vm,
                            "",
                            |vm, _, a| await_continue(vm, a, 1),
                            1,
                            vec![Value::Obj(g)],
                        );
                        perform_then(vm, p, Value::Obj(on_ful), Value::Obj(on_rej), None);
                        vm.temp_roots.truncate(vm.temp_roots.len() - 2);
                        return Ok(());
                    }
                    Ok(_) => unreachable!(),
                    Err(Abrupt::Throw(e)) => {
                        value = e;
                        mode = 1;
                    }
                    Err(t) => return Err(t),
                }
            }
            Ok(Resumed::Return(v)) => {
                vm.call(&slots[1], Value::Undefined, &[v])?;
                return Ok(());
            }
            Ok(Resumed::Yield(..)) => {
                return Err(type_error(
                    vm,
                    "unsupported: yield inside an async function",
                ));
            }
            Err(Abrupt::Throw(e)) => {
                vm.call(&slots[2], Value::Undefined, &[e])?;
                return Ok(());
            }
            Err(t) => return Err(t),
        }
    }
}

fn await_continue(vm: &mut Vm, a: &[Value], mode: u8) -> Result<Value, Abrupt> {
    let s = slots_of(vm);
    let Value::Obj(g) = s[0] else { unreachable!() };
    async_step(vm, g, arg(a, 0), mode)?;
    Ok(Value::Undefined)
}

// ---------- builtins ----------

fn this_promise(vm: &mut Vm, t: &Value, what: &str) -> Result<ObjRef, Abrupt> {
    match t {
        Value::Obj(o) if is_promise(vm, t) => Ok(*o),
        _ => Err(type_error(
            vm,
            &format!("Method Promise.prototype.{what} called on incompatible receiver"),
        )),
    }
}

pub fn install(vm: &mut Vm) {
    let op = vm.intr.object_proto;
    let proto = vm.alloc(Some(op), Kind::Ordinary);
    vm.promise_proto = Some(proto);
    let ctor = vm.native(
        "Promise",
        |vm, t, a| {
            if !vm.constructing {
                return Err(type_error(
                    vm,
                    "Promise constructor cannot be invoked without 'new'",
                ));
            }
            let exec = arg(a, 0);
            if !vm.is_callable(&exec) {
                return Err(type_error(vm, "Promise resolver is not a function"));
            }
            let Value::Obj(p) = t else { unreachable!() };
            vm.heap.get_mut(p).kind = Kind::Promise(Box::new(pending_state()));
            let (res, rej) = create_resolving_functions(vm, p);
            rooted(vm, &[res.clone(), rej.clone()], |vm| {
                match vm.call(&exec, Value::Undefined, &[res, rej.clone()]) {
                    Ok(_) => {}
                    Err(Abrupt::Throw(e)) => {
                        vm.call(&rej, Value::Undefined, &[e])?;
                    }
                    Err(t) => return Err(t),
                }
                Ok(Value::Obj(p))
            })
        },
        1,
        true,
    );
    vm.promise_ctor = Some(ctor);
    vm.host_roots.push(ctor);
    vm.host_roots.push(proto);
    let h = vm.heap.get_mut(ctor);
    h.props.define(key("prototype"), Value::Obj(proto), 0);
    vm.heap
        .get_mut(proto)
        .props
        .define(key("constructor"), Value::Obj(ctor), HIDDEN);
    let tag = PKey::Y(vm.wks.to_string_tag.clone());
    vm.heap
        .get_mut(proto)
        .props
        .define(tag, js("Promise"), CONFIGURABLE);
    let g = vm.global;
    vm.heap
        .get_mut(g)
        .props
        .define(key("Promise"), Value::Obj(ctor), HIDDEN);
    let sp = vm.native("get [Symbol.species]", |_, t, _| Ok(t), 0, false);
    let k = PKey::Y(vm.wks.species.clone());
    vm.define_accessor(ctor, k, Value::Obj(sp), true, CONFIGURABLE);

    vm.define_native(
        proto,
        "then",
        |vm, t, a| {
            let p = this_promise(vm, &t, "then")?;
            let pc = promise_ctor(vm);
            let c = species_constructor(vm, &t, pc)?;
            let cap = new_capability(vm, &c)?;
            let out = cap.promise.clone();
            perform_then(vm, p, arg(a, 0), arg(a, 1), Some(cap));
            Ok(out)
        },
        2,
    );
    vm.define_native(
        proto,
        "catch",
        |vm, t, a| {
            let then = vm.get(&t, &key("then"))?;
            vm.call(&then, t, &[Value::Undefined, arg(a, 0)])
        },
        1,
    );
    vm.define_native(
        proto,
        "finally",
        |vm, t, a| {
            if !matches!(t, Value::Obj(_)) {
                return Err(type_error(
                    vm,
                    "Promise.prototype.finally called on a non-object",
                ));
            }
            let pc = promise_ctor(vm);
            let c = species_constructor(vm, &t, pc)?;
            let on_finally = arg(a, 0);
            let (tf, cf) = if !vm.is_callable(&on_finally) {
                (on_finally.clone(), on_finally)
            } else {
                let slots = vec![on_finally, c];
                let tf = native_closure(
                    vm,
                    "",
                    |vm, _, a| finally_step(vm, arg(a, 0), false),
                    1,
                    slots.clone(),
                );
                vm.temp_roots.push(Value::Obj(tf));
                let cf = native_closure(
                    vm,
                    "",
                    |vm, _, a| finally_step(vm, arg(a, 0), true),
                    1,
                    slots,
                );
                vm.temp_roots.pop();
                (Value::Obj(tf), Value::Obj(cf))
            };
            rooted(vm, &[tf.clone(), cf.clone()], |vm| {
                let then = vm.get(&t, &key("then"))?;
                vm.call(&then, t.clone(), &[tf, cf])
            })
        },
        1,
    );

    vm.define_native(
        ctor,
        "resolve",
        |vm, t, a| {
            if !matches!(t, Value::Obj(_)) {
                return Err(type_error(vm, "Promise.resolve called on a non-object"));
            }
            promise_resolve(vm, &t, arg(a, 0))
        },
        1,
    );
    vm.define_native(
        ctor,
        "reject",
        |vm, t, a| {
            let cap = new_capability(vm, &t)?;
            rooted(vm, &[cap.promise.clone(), cap.reject.clone()], |vm| {
                vm.call(&cap.reject, Value::Undefined, &[arg(a, 0)])?;
                Ok(cap.promise.clone())
            })
        },
        1,
    );
    vm.define_native(
        ctor,
        "withResolvers",
        |vm, t, _| {
            let cap = new_capability(vm, &t)?;
            let o = vm.new_object();
            let h = vm.heap.get_mut(o);
            h.props.set(key("promise"), cap.promise, DEFAULT_FLAGS);
            h.props.set(key("resolve"), cap.resolve, DEFAULT_FLAGS);
            h.props.set(key("reject"), cap.reject, DEFAULT_FLAGS);
            Ok(Value::Obj(o))
        },
        0,
    );
    vm.define_native(
        ctor,
        "try",
        |vm, t, a| {
            if !matches!(t, Value::Obj(_)) {
                return Err(type_error(vm, "Promise.try called on a non-object"));
            }
            let cap = new_capability(vm, &t)?;
            rooted(
                vm,
                &[cap.promise.clone(), cap.resolve.clone(), cap.reject.clone()],
                |vm| {
                    let rest: Vec<Value> = a.iter().skip(1).cloned().collect();
                    match vm.call(&arg(a, 0), Value::Undefined, &rest) {
                        Ok(v) => vm.call(&cap.resolve, Value::Undefined, &[v])?,
                        Err(Abrupt::Throw(e)) => vm.call(&cap.reject, Value::Undefined, &[e])?,
                        Err(t) => return Err(t),
                    };
                    Ok(cap.promise.clone())
                },
            )
        },
        1,
    );
    vm.define_native(
        ctor,
        "all",
        |vm, t, a| combinator(vm, t, arg(a, 0), Comb::All),
        1,
    );
    vm.define_native(
        ctor,
        "allSettled",
        |vm, t, a| combinator(vm, t, arg(a, 0), Comb::AllSettled),
        1,
    );
    vm.define_native(
        ctor,
        "any",
        |vm, t, a| combinator(vm, t, arg(a, 0), Comb::Any),
        1,
    );
    vm.define_native(
        ctor,
        "race",
        |vm, t, a| combinator(vm, t, arg(a, 0), Comb::Race),
        1,
    );
    install_aggregate_error(vm);
}

/// thenFinally / catchFinally (27.2.5.3.1-2). Slots: [onFinally, C].
fn finally_step(vm: &mut Vm, v: Value, is_catch: bool) -> Result<Value, Abrupt> {
    let s = slots_of(vm);
    let result = vm.call(&s[0], Value::Undefined, &[])?;
    let p = promise_resolve(vm, &s[1], result)?;
    let thunk: NativeFn = if is_catch {
        |vm, _, _| Err(Abrupt::Throw(slots_of(vm)[0].clone()))
    } else {
        |vm, _, _| Ok(slots_of(vm)[0].clone())
    };
    let f = native_closure(vm, "", thunk, 0, vec![v]);
    rooted(vm, &[p.clone(), Value::Obj(f)], |vm| {
        let then = vm.get(&p, &key("then"))?;
        vm.call(&then, p.clone(), &[Value::Obj(f)])
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Comb {
    All,
    AllSettled,
    Any,
    Race,
}

/// Promise.all / allSettled / any / race (27.2.4.1-5).
fn combinator(vm: &mut Vm, c: Value, iterable: Value, kind: Comb) -> Result<Value, Abrupt> {
    let cap = new_capability(vm, &c)?;
    let roots = [
        c.clone(),
        iterable.clone(),
        cap.promise.clone(),
        cap.resolve.clone(),
        cap.reject.clone(),
    ];
    rooted(vm, &roots, |vm| {
        let reject_with = |vm: &mut Vm, e: Abrupt| -> Result<Value, Abrupt> {
            match e {
                Abrupt::Throw(e) => {
                    vm.call(&cap.reject, Value::Undefined, &[e])?;
                    Ok(cap.promise.clone())
                }
                t => Err(t),
            }
        };
        let resolve = match vm.get(&c, &key("resolve")) {
            Ok(r) if vm.is_callable(&r) => r,
            Ok(_) => {
                let e = type_error(vm, "Promise resolve is not a function");
                return reject_with(vm, e);
            }
            Err(e) => return reject_with(vm, e),
        };
        vm.temp_roots.push(resolve.clone());
        let rec = match get_iterator(vm, &iterable) {
            Ok(r) => r,
            Err(e) => return reject_with(vm, e),
        };
        vm.temp_roots.push(rec.iterator.clone());
        vm.temp_roots.push(rec.next.clone());
        let values = vm.new_array(vec![]);
        vm.temp_roots.push(Value::Obj(values));
        let remaining = cell(vm, Value::Num(1.0));
        vm.temp_roots.push(remaining.clone());
        let finish = |vm: &mut Vm| -> Result<(), Abrupt> {
            let arr = match &vm.heap.get(values).kind {
                Kind::Array(items) => items.clone(),
                _ => vec![],
            };
            let out = vm.new_array(arr);
            if kind == Comb::Any {
                let e = make_aggregate_error(vm, out);
                vm.call(&cap.reject, Value::Undefined, &[e])?;
            } else {
                vm.call(&cap.resolve, Value::Undefined, &[Value::Obj(out)])?;
            }
            Ok(())
        };
        let mut index = 0usize;
        loop {
            let next = match iterator_step_value(vm, &rec) {
                Ok(v) => v,
                Err(e) => return reject_with(vm, e),
            };
            let Some(v) = next else {
                if kind != Comb::Race {
                    let n = dec(vm, &remaining);
                    if n == 0.0 {
                        if let Err(e) = finish(vm) {
                            return reject_with(vm, e);
                        }
                    }
                }
                return Ok(cap.promise.clone());
            };
            let r = (|| {
                if kind != Comb::Race {
                    if let Kind::Array(items) = &mut vm.heap.get_mut(values).kind {
                        items.push(Value::Undefined);
                    }
                }
                let next_promise = vm.call(&resolve, c.clone(), &[v])?;
                vm.temp_roots.push(next_promise.clone());
                let (on_ful, on_rej) = match kind {
                    Comb::Race => (cap.resolve.clone(), cap.reject.clone()),
                    _ => {
                        let called = cell(vm, Value::Bool(false));
                        let slots = vec![
                            called,
                            Value::Num(index as f64),
                            Value::Obj(values),
                            cap.resolve.clone(),
                            cap.reject.clone(),
                            remaining.clone(),
                            Value::Num(kind as u8 as f64),
                        ];
                        let f = native_closure(vm, "", element_fn_ful, 1, slots.clone());
                        vm.temp_roots.push(Value::Obj(f));
                        let r = native_closure(vm, "", element_fn_rej, 1, slots);
                        vm.temp_roots.push(Value::Obj(r));
                        let n = cell_get(vm, &remaining);
                        if let Value::Num(n) = n {
                            cell_set(vm, &remaining, Value::Num(n + 1.0));
                        }
                        match kind {
                            Comb::All => (Value::Obj(f), cap.reject.clone()),
                            Comb::AllSettled => (Value::Obj(f), Value::Obj(r)),
                            _ => (cap.resolve.clone(), Value::Obj(r)),
                        }
                    }
                };
                let then = vm.get(&next_promise, &key("then"))?;
                vm.call(&then, next_promise, &[on_ful, on_rej])?;
                Ok(())
            })();
            if let Err(e) = r {
                let e = iterator_close_on_error(vm, &rec, e);
                return reject_with(vm, e);
            }
            index += 1;
        }
    })
}

fn dec(vm: &mut Vm, c: &Value) -> f64 {
    let n = match cell_get(vm, c) {
        Value::Num(n) => n - 1.0,
        _ => 0.0,
    };
    cell_set(vm, c, Value::Num(n));
    n
}

/// Promise.all/allSettled/any element functions. Slots:
/// [alreadyCalled, index, values, resolve, reject, remaining, kind].
fn element_fn(vm: &mut Vm, x: Value, rejected: bool) -> Result<Value, Abrupt> {
    let s = slots_of(vm);
    if cell_get(vm, &s[0]) == Value::Bool(true) {
        return Ok(Value::Undefined);
    }
    cell_set(vm, &s[0], Value::Bool(true));
    let Value::Num(i) = s[1] else { unreachable!() };
    let Value::Obj(values) = s[2] else {
        unreachable!()
    };
    let kind = match s[6] {
        Value::Num(n) if n == Comb::AllSettled as u8 as f64 => Comb::AllSettled,
        Value::Num(n) if n == Comb::Any as u8 as f64 => Comb::Any,
        _ => Comb::All,
    };
    let v = if kind == Comb::AllSettled {
        let o = vm.new_object();
        let st = if rejected { "rejected" } else { "fulfilled" };
        let h = vm.heap.get_mut(o);
        h.props.set(key("status"), js(st), DEFAULT_FLAGS);
        h.props.set(
            key(if rejected { "reason" } else { "value" }),
            x,
            DEFAULT_FLAGS,
        );
        Value::Obj(o)
    } else {
        x
    };
    if let Kind::Array(items) = &mut vm.heap.get_mut(values).kind {
        if let Some(slot) = items.get_mut(i as usize) {
            *slot = v;
        }
    }
    if dec(vm, &s[5]) == 0.0 {
        let arr = match &vm.heap.get(values).kind {
            Kind::Array(items) => items.clone(),
            _ => vec![],
        };
        let out = vm.new_array(arr);
        if kind == Comb::Any {
            let e = make_aggregate_error(vm, out);
            vm.call(&s[4], Value::Undefined, &[e])?;
        } else {
            vm.call(&s[3], Value::Undefined, &[Value::Obj(out)])?;
        }
    }
    Ok(Value::Undefined)
}

fn element_fn_ful(vm: &mut Vm, _t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    element_fn(vm, arg(a, 0), false)
}

fn element_fn_rej(vm: &mut Vm, _t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    element_fn(vm, arg(a, 0), true)
}

fn make_aggregate_error(vm: &mut Vm, errors: ObjRef) -> Value {
    let proto = vm
        .extra_error_protos
        .iter()
        .find(|(n, _)| *n == "AggregateError")
        .map(|(_, p)| *p)
        .unwrap_or(vm.intr.error_proto);
    let e = vm.alloc(Some(proto), Kind::Error);
    vm.heap
        .get_mut(e)
        .props
        .set(key("errors"), Value::Obj(errors), HIDDEN);
    Value::Obj(e)
}

/// AggregateError (20.5.7).
fn install_aggregate_error(vm: &mut Vm) {
    let ep = vm.intr.error_proto;
    let proto = vm.alloc(Some(ep), Kind::Ordinary);
    vm.host_roots.push(proto);
    vm.extra_error_protos.push(("AggregateError", proto));
    let c = vm.native(
        "AggregateError",
        |vm, t, a| {
            let proto = vm
                .extra_error_protos
                .iter()
                .find(|(n, _)| *n == "AggregateError")
                .map(|(_, p)| *p)
                .unwrap();
            let o = match (vm.constructing, &t) {
                (true, Value::Obj(o)) => *o,
                _ => vm.alloc(Some(proto), Kind::Ordinary),
            };
            vm.heap.get_mut(o).kind = Kind::Error;
            rooted(vm, &[Value::Obj(o)], |vm| {
                let m = arg(a, 1);
                if !matches!(m, Value::Undefined) {
                    let s = vm.to_string(&m)?;
                    vm.heap
                        .get_mut(o)
                        .props
                        .define(key("message"), Value::Str(s), HIDDEN);
                }
                if let Value::Obj(opts) = arg(a, 2) {
                    if vm.has_property(&Value::Obj(opts), &key("cause")) {
                        let cause = vm.get(&Value::Obj(opts), &key("cause"))?;
                        vm.heap.get_mut(o).props.define(key("cause"), cause, HIDDEN);
                    }
                }
                let rec = get_iterator(vm, &arg(a, 0))?;
                let mut list = vec![];
                while let Some(v) = iterator_step_value(vm, &rec)? {
                    vm.temp_roots.push(v.clone());
                    list.push(v);
                }
                let arr = vm.new_array(list);
                vm.heap
                    .get_mut(o)
                    .props
                    .define(key("errors"), Value::Obj(arr), HIDDEN);
                Ok(Value::Obj(o))
            })
        },
        2,
        true,
    );
    let ec = match vm.get(&Value::Obj(vm.global), &key("Error")) {
        Ok(Value::Obj(e)) => Some(e),
        _ => None,
    };
    vm.heap.get_mut(c).proto = ec;
    vm.heap
        .get_mut(c)
        .props
        .define(key("prototype"), Value::Obj(proto), 0);
    let h = vm.heap.get_mut(proto);
    h.props.define(key("constructor"), Value::Obj(c), HIDDEN);
    h.props.define(key("name"), js("AggregateError"), HIDDEN);
    h.props.define(key("message"), js(""), HIDDEN);
    let g = vm.global;
    vm.heap
        .get_mut(g)
        .props
        .define(key("AggregateError"), Value::Obj(c), HIDDEN);
}
