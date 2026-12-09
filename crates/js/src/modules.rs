//! ECMAScript modules (ECMA-262 16.2, subset): source text module records, loading through a
//! host hook, linking (ResolveExport with star exports, ambiguity and cycle detection),
//! module namespace objects, evaluation in post-order with top-level await, dynamic
//! `import()` and `import.meta`.
//!
//! Representation: each module compiles to an async function (see
//! `compiler::compile_module`). Instantiation calls it: hoisting runs and each local export
//! registers a getter closure (`() => binding`, which yields TDZ ReferenceErrors and live
//! values), then the body suspends on `%start`. Evaluation resolves `%start` and drains the
//! job queue until the module's promise settles.
//!
//! Deviations: namespace objects use accessor properties (spec: exotic data-like properties;
//! `getOwnPropertyDescriptor` reports get/set instead of value/writable); asynchronous
//! dependencies evaluate sequentially (no parallel TLA graph scheduling); a module whose
//! top-level await does not settle within the job queue reports an error.
use crate::ast::ExportEntry;
use crate::builtins_promise::{fulfill_promise, native_closure, new_promise, reject_promise};
use crate::vm::{js, key, rust_string, Abrupt, Kind, ObjRef, PKey, Value, Vm};
use std::collections::HashMap;

/// Host hooks (HostLoadImportedModule): resolve a specifier against a referrer to a module
/// key (URL), and fetch its source text.
pub trait ModuleHost {
    fn resolve(&mut self, referrer: &str, specifier: &str) -> Result<String, String>;
    fn load(&mut self, url: &str) -> Result<String, String>;
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Status {
    Linked,
    Evaluating,
    Evaluated,
}

struct Rec {
    url: String,
    status: Status,
    requested: Vec<usize>,
    indirect: Vec<ExportEntry>,
    local: Vec<String>,
    getters: HashMap<String, Value>,
    namespace: Option<ObjRef>,
    start: Option<Value>,
    promise: Option<Value>,
    error: Option<Value>,
    wrapper: Option<std::rc::Rc<crate::compiler::FuncCode>>,
    /// Specifier -> record index.
    spec_map: HashMap<String, usize>,
    /// Import entries (specifier, imported name; None for namespace imports).
    imports: Vec<(String, Option<String>)>,
}

#[derive(Default)]
pub struct Registry {
    recs: Vec<Rec>,
    by_url: HashMap<String, usize>,
}

fn throw(vm: &mut Vm, kind: &str, m: String) -> Abrupt {
    vm.error(kind, m)
}

fn root(vm: &mut Vm, v: &Value) {
    if let Value::Obj(o) = v {
        vm.host_roots.push(*o);
    }
}

fn callee_slots(vm: &Vm) -> Vec<Value> {
    match vm.native_callee.map(|c| &vm.heap.get(c).kind) {
        Some(Kind::NativeClosure { slots, .. }) => slots.clone(),
        _ => vec![],
    }
}

fn host(vm: &mut Vm) -> Result<Box<dyn ModuleHost>, Abrupt> {
    vm.module_host.take().ok_or_else(|| {
        throw(
            vm,
            "TypeError",
            "modules are not available in this context".into(),
        )
    })
}

/// Load (parse and compile) a module graph rooted at `url`.
fn load(vm: &mut Vm, url: &str, source: Option<String>) -> Result<usize, Abrupt> {
    if let Some(i) = vm.modules.by_url.get(url) {
        return Ok(*i);
    }
    let src = match source {
        Some(s) => s,
        None => {
            let mut h = host(vm)?;
            let r = h.load(url);
            vm.module_host = Some(h);
            r.map_err(|e| throw(vm, "TypeError", format!("Cannot load module '{url}': {e}")))?
        }
    };
    let m = match crate::parser::parse_module(&src) {
        Ok(m) => m,
        Err(crate::parser::ParseError::SyntaxError(e, line)) => {
            return Err(throw(
                vm,
                "SyntaxError",
                format!("{e} (line {line}) in {url}"),
            ))
        }
        Err(crate::parser::ParseError::Unsupported(u)) => {
            return Err(Abrupt::Throw(js(&format!("%unsupported%{u}"))))
        }
        Err(crate::parser::ParseError::LimitExceeded(l)) => {
            return Err(throw(vm, "RangeError", format!("{l:?} in {url}")))
        }
    };
    let mc = crate::compiler::compile_module(&m).map_err(|e| match e {
        crate::compiler::CompileError::Unsupported(u) => {
            Abrupt::Throw(js(&format!("%unsupported%{u}")))
        }
        crate::compiler::CompileError::SyntaxError(s) => throw(vm, "SyntaxError", s),
    })?;
    let idx = vm.modules.recs.len();
    vm.modules.by_url.insert(url.to_string(), idx);
    vm.modules.recs.push(Rec {
        url: url.to_string(),
        status: Status::Linked,
        requested: vec![],
        indirect: mc.indirect.clone(),
        local: mc.local.clone(),
        getters: HashMap::new(),
        namespace: None,
        start: None,
        promise: None,
        error: None,
        wrapper: Some(mc.code.clone()),
        spec_map: HashMap::new(),
        imports: mc.imports.clone(),
    });
    let mut req = vec![];
    for spec in &mc.requests {
        let mut h = host(vm)?;
        let r = h.resolve(url, spec);
        vm.module_host = Some(h);
        let target = r.map_err(|e| {
            throw(
                vm,
                "TypeError",
                format!("Cannot resolve '{spec}' from {url}: {e}"),
            )
        })?;
        let t = load(vm, &target, None)?;
        req.push(t);
        vm.modules.recs[idx].spec_map.insert(spec.clone(), t);
    }
    vm.modules.recs[idx].requested = req;
    Ok(idx)
}

/// GetExportedNames (16.2.1.6.2).
fn exported_names(vm: &Vm, idx: usize, seen: &mut Vec<usize>) -> Vec<String> {
    if seen.contains(&idx) {
        return vec![];
    }
    seen.push(idx);
    let r = &vm.modules.recs[idx];
    let mut out: Vec<String> = r.local.clone();
    for e in &r.indirect {
        match e {
            ExportEntry::Indirect { export, .. } | ExportEntry::StarAs { export, .. } => {
                out.push(export.clone())
            }
            ExportEntry::Local { export, .. } => out.push(export.clone()),
            ExportEntry::Star { module } => {
                if let Some(t) = resolve_spec(vm, idx, module) {
                    for n in exported_names(vm, t, seen) {
                        if n != "default" && !out.contains(&n) {
                            out.push(n);
                        }
                    }
                }
            }
        }
    }
    out
}

/// The record index for a specifier requested by module `idx`.
fn resolve_spec(vm: &Vm, idx: usize, spec: &str) -> Option<usize> {
    vm.modules.recs[idx].spec_map.get(spec).copied()
}

#[derive(Debug, Clone, PartialEq)]
enum Resolution {
    /// (module, local export name registered by %register)
    Binding(usize, String),
    /// Namespace of a module.
    Namespace(usize),
    Ambiguous,
    NotFound,
}

/// ResolveExport (16.2.1.6.3).
fn resolve_export(vm: &Vm, idx: usize, name: &str, set: &mut Vec<(usize, String)>) -> Resolution {
    if set.iter().any(|(m, n)| *m == idx && n == name) {
        return Resolution::NotFound; // circular import request
    }
    set.push((idx, name.to_string()));
    let r = &vm.modules.recs[idx];
    if r.local.iter().any(|n| n == name) {
        return Resolution::Binding(idx, name.to_string());
    }
    for e in &r.indirect {
        match e {
            ExportEntry::Indirect {
                export,
                module,
                import,
            } if export == name => {
                let Some(t) = resolve_spec(vm, idx, module) else {
                    return Resolution::NotFound;
                };
                return resolve_export(vm, t, import, set);
            }
            ExportEntry::StarAs { export, module } if export == name => {
                return match resolve_spec(vm, idx, module) {
                    Some(t) => Resolution::Namespace(t),
                    None => Resolution::NotFound,
                };
            }
            _ => {}
        }
    }
    if name == "default" {
        return Resolution::NotFound;
    }
    let mut star: Option<Resolution> = None;
    for e in &r.indirect {
        if let ExportEntry::Star { module } = e {
            let Some(t) = resolve_spec(vm, idx, module) else {
                continue;
            };
            let res = resolve_export(vm, t, name, set);
            match res {
                Resolution::Ambiguous => return Resolution::Ambiguous,
                Resolution::NotFound => {}
                res => match &star {
                    None => star = Some(res),
                    Some(s) if *s != res => return Resolution::Ambiguous,
                    Some(_) => {}
                },
            }
        }
    }
    star.unwrap_or(Resolution::NotFound)
}

/// Namespace object (16.2.1.11 GetModuleNamespace; accessor approximation).
fn namespace(vm: &mut Vm, idx: usize) -> ObjRef {
    if let Some(n) = vm.modules.recs[idx].namespace {
        return n;
    }
    let ns = vm.alloc(None, Kind::Ordinary);
    vm.host_roots.push(ns);
    vm.modules.recs[idx].namespace = Some(ns);
    let mut names: Vec<String> = exported_names(vm, idx, &mut vec![]);
    names.retain(|n| {
        !matches!(
            resolve_export(vm, idx, n, &mut vec![]),
            Resolution::Ambiguous | Resolution::NotFound
        )
    });
    names.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    names.dedup();
    for n in names {
        let g = native_closure(vm, "", ns_get, 0, vec![Value::Num(idx as f64), js(&n)]);
        vm.host_roots.push(g);
        vm.define_accessor(ns, key(&n), Value::Obj(g), true, crate::vm::ENUMERABLE);
    }
    let tag = PKey::Y(vm.wks.to_string_tag.clone());
    vm.heap.get_mut(ns).props.set(tag, js("Module"), 0);
    vm.heap.get_mut(ns).extensible = false;
    ns
}

fn ns_get(vm: &mut Vm, _t: Value, _a: &[Value]) -> Result<Value, Abrupt> {
    let s = callee_slots(vm);
    let (Some(Value::Num(i)), Some(Value::Str(n))) = (s.first(), s.get(1)) else {
        return Ok(Value::Undefined);
    };
    let name = rust_string(n);
    read_export(vm, *i as usize, &name)
}

fn read_export(vm: &mut Vm, idx: usize, name: &str) -> Result<Value, Abrupt> {
    match resolve_export(vm, idx, name, &mut vec![]) {
        Resolution::Binding(m, local) => {
            let g = vm.modules.recs[m].getters.get(&local).cloned();
            match g {
                Some(g) => vm.call(&g, Value::Undefined, &[]),
                // Not instantiated yet (cycle before instantiation): TDZ.
                None => Err(throw(
                    vm,
                    "ReferenceError",
                    format!("Cannot access '{name}' before initialization"),
                )),
            }
        }
        Resolution::Namespace(m) => Ok(Value::Obj(namespace(vm, m))),
        _ => Ok(Value::Undefined),
    }
}

fn register(vm: &mut Vm, _t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let s = callee_slots(vm);
    let Some(Value::Num(i)) = s.first() else {
        return Ok(Value::Undefined);
    };
    let (Some(Value::Str(n)), Some(g)) = (a.first(), a.get(1)) else {
        return Ok(Value::Undefined);
    };
    root(vm, g);
    let n = rust_string(n);
    vm.modules.recs[*i as usize].getters.insert(n, g.clone());
    Ok(Value::Undefined)
}

/// Instantiate (Link, 16.2.1.5.1 subset): check imports resolve, then call every module
/// function in post-order (hoisting + export registration).
fn link(vm: &mut Vm, root_idx: usize) -> Result<(), Abrupt> {
    let mut order = vec![];
    fn post(vm: &Vm, i: usize, seen: &mut Vec<usize>, order: &mut Vec<usize>) {
        if seen.contains(&i) {
            return;
        }
        seen.push(i);
        for &d in &vm.modules.recs[i].requested {
            post(vm, d, seen, order);
        }
        order.push(i);
    }
    post(vm, root_idx, &mut vec![], &mut order);
    // Import and re-export resolution errors are SyntaxErrors at link time.
    for &i in &order {
        let Some(code) = vm.modules.recs[i].wrapper.clone() else {
            continue;
        };
        let _ = code;
        for imp in vm.modules.recs[i].imports.clone() {
            if let (Some(t), Some(name)) = (resolve_spec(vm, i, &imp.0), imp.1) {
                match resolve_export(vm, t, &name, &mut vec![]) {
                    Resolution::NotFound => {
                        return Err(throw(vm, "SyntaxError", format!("The requested module '{}' does not provide an export named '{name}'", imp.0)))
                    }
                    Resolution::Ambiguous => {
                        return Err(throw(vm, "SyntaxError", format!("The requested module '{}' contains conflicting star exports for name '{name}'", imp.0)))
                    }
                    _ => {}
                }
            }
        }
        for e in vm.modules.recs[i].indirect.clone() {
            if let ExportEntry::Indirect { export, .. } = &e {
                if matches!(
                    resolve_export(vm, i, export, &mut vec![]),
                    Resolution::NotFound | Resolution::Ambiguous
                ) {
                    return Err(throw(
                        vm,
                        "SyntaxError",
                        format!("Indirect export '{export}' cannot be resolved"),
                    ));
                }
            }
        }
    }
    for &i in &order {
        let Some(code) = vm.modules.recs[i].wrapper.take() else {
            continue;
        };
        let func = vm.run_script(code)?;
        root(vm, &func);
        let mut args = vec![];
        for &d in &vm.modules.recs[i].requested.clone() {
            args.push(Value::Obj(namespace(vm, d)));
        }
        let reg = native_closure(vm, "register", register, 2, vec![Value::Num(i as f64)]);
        vm.host_roots.push(reg);
        let start = new_promise(vm);
        vm.host_roots.push(start);
        let meta = vm.alloc(None, Kind::Ordinary);
        vm.host_roots.push(meta);
        let u = js(&vm.modules.recs[i].url);
        vm.heap
            .get_mut(meta)
            .props
            .set(key("url"), u, crate::vm::DEFAULT_FLAGS);
        let imp = native_closure(
            vm,
            "import",
            dynamic_import,
            1,
            vec![js(&vm.modules.recs[i].url.clone())],
        );
        vm.host_roots.push(imp);
        args.extend([
            Value::Obj(reg),
            Value::Obj(start),
            Value::Obj(meta),
            Value::Obj(imp),
        ]);
        let p = vm.call(&func, Value::Undefined, &args)?;
        root(vm, &p);
        let r = &mut vm.modules.recs[i];
        r.start = Some(Value::Obj(start));
        r.promise = Some(p);
    }
    Ok(())
}

/// Evaluate (16.2.1.5.3 subset): dependencies first, then this module; each module runs
/// until its promise settles.
fn evaluate(vm: &mut Vm, i: usize) -> Result<(), Abrupt> {
    match vm.modules.recs[i].status {
        Status::Evaluated => {
            return match vm.modules.recs[i].error.clone() {
                Some(e) => Err(Abrupt::Throw(e)),
                None => Ok(()),
            }
        }
        Status::Evaluating => return Ok(()), // cycle: already in progress
        Status::Linked => {}
    }
    vm.modules.recs[i].status = Status::Evaluating;
    for d in vm.modules.recs[i].requested.clone() {
        if let Err(e) = evaluate(vm, d) {
            let v = match &e {
                Abrupt::Throw(v) => v.clone(),
                Abrupt::Terminate(_) => return Err(e),
            };
            vm.modules.recs[i].status = Status::Evaluated;
            vm.modules.recs[i].error = Some(v);
            return Err(e);
        }
    }
    let (start, p) = (
        vm.modules.recs[i].start.clone(),
        vm.modules.recs[i].promise.clone(),
    );
    if let Some(Value::Obj(s)) = start {
        fulfill_promise(vm, s, Value::Undefined);
    }
    crate::builtins_promise::run_jobs(vm)?;
    vm.modules.recs[i].status = Status::Evaluated;
    let state = p.as_ref().and_then(|p| promise_state(vm, p));
    match state {
        Some(Ok(_)) => Ok(()),
        Some(Err(e)) => {
            vm.modules.recs[i].error = Some(e.clone());
            Err(Abrupt::Throw(e))
        }
        None => {
            let e = throw(vm, "Error", "module top-level await did not settle".into());
            if let Abrupt::Throw(v) = &e {
                vm.modules.recs[i].error = Some(v.clone());
            }
            Err(e)
        }
    }
}

/// Settled state of a promise: Some(Ok(value)) / Some(Err(reason)); None while pending.
fn promise_state(vm: &mut Vm, p: &Value) -> Option<Result<Value, Value>> {
    let Value::Obj(o) = p else { return None };
    match &mut vm.heap.get_mut(*o).kind {
        Kind::Promise(st) => match st.status {
            crate::vm::PromiseStatus::Fulfilled => Some(Ok(st.result.clone())),
            crate::vm::PromiseStatus::Rejected => {
                st.handled = true;
                Some(Err(st.result.clone()))
            }
            crate::vm::PromiseStatus::Pending => None,
        },
        _ => None,
    }
}

/// Load, link and evaluate a module graph (entry point for hosts and test runners).
/// `source`: the root module's source text if already available.
pub fn run_module(vm: &mut Vm, url: &str, source: Option<String>) -> Result<ObjRef, Abrupt> {
    let i = load(vm, url, source)?;
    link(vm, i)?;
    evaluate(vm, i)?;
    Ok(namespace(vm, i))
}

/// `import(specifier)` (13.3.10): resolves relative to the calling module (closure slot) or
/// the host's script base; returns a promise for the namespace.
fn dynamic_import(vm: &mut Vm, _t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let referrer = match callee_slots(vm).first() {
        Some(Value::Str(s)) => rust_string(s),
        _ => vm.module_base.clone(),
    };
    let p = new_promise(vm);
    let spec = match vm.to_string(&a.first().cloned().unwrap_or(Value::Undefined)) {
        Ok(s) => rust_string(&s),
        Err(Abrupt::Throw(e)) => {
            reject_promise(vm, p, e);
            return Ok(Value::Obj(p));
        }
        Err(t) => return Err(t),
    };
    let r = (|| -> Result<ObjRef, Abrupt> {
        let mut h = host(vm)?;
        let res = h.resolve(&referrer, &spec);
        vm.module_host = Some(h);
        let url =
            res.map_err(|e| throw(vm, "TypeError", format!("Cannot resolve '{spec}': {e}")))?;
        run_module(vm, &url, None)
    })();
    match r {
        Ok(ns) => fulfill_promise(vm, p, Value::Obj(ns)),
        Err(Abrupt::Throw(e)) => reject_promise(vm, p, e),
        Err(t) => return Err(t),
    }
    Ok(Value::Obj(p))
}

/// Install the global `%import` used by `import()` in classic scripts.
pub fn install(vm: &mut Vm) {
    let f = native_closure(vm, "import", dynamic_import, 1, vec![]);
    let g = vm.global;
    vm.heap
        .get_mut(g)
        .props
        .set(key("%import"), Value::Obj(f), 0);
}
