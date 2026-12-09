//! Dynamic code: %eval% (indirect eval, 19.2.1) and the Function, GeneratorFunction and
//! AsyncFunction constructors (CreateDynamicFunction, 20.2.1.1.1). Direct eval is handled by
//! the VM (Op::CallEval) using the static scope captured at the call site.
use crate::ast::{Expr, Stmt};
use crate::vm::*;

fn arg(a: &[Value], i: usize) -> Value {
    a.get(i).cloned().unwrap_or(Value::Undefined)
}

fn syntax_error(vm: &mut Vm, m: String) -> Abrupt {
    vm.error("SyntaxError", m)
}

fn parse_err(vm: &mut Vm, e: crate::parser::ParseError) -> Abrupt {
    match e {
        crate::parser::ParseError::SyntaxError(m, line) => {
            syntax_error(vm, format!("{m} (line {line})"))
        }
        crate::parser::ParseError::Unsupported(u) => syntax_error(vm, format!("unsupported: {u}")),
        crate::parser::ParseError::LimitExceeded(l) => vm.error("RangeError", l.to_string()),
    }
}

/// PerformEval with direct = false: global scope, sloppy unless the code says otherwise.
fn indirect_eval(vm: &mut Vm, _t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let x = arg(a, 0);
    let Value::Str(src) = x else { return Ok(x) };
    let text = String::from_utf16_lossy(&src);
    let prog = crate::parser::parse_script(&text).map_err(|e| parse_err(vm, e))?;
    let code = match crate::compiler::compile_eval(&prog, None) {
        Ok(c) => c,
        Err(crate::compiler::CompileError::SyntaxError(m)) => return Err(syntax_error(vm, m)),
        Err(crate::compiler::CompileError::Unsupported(u)) => {
            return Err(syntax_error(vm, format!("unsupported: {u}")))
        }
    };
    let g = vm.global;
    vm.run_eval_code(code, None, Value::Obj(g), Value::Undefined, None, None)
}

#[derive(Clone, Copy, PartialEq)]
enum DynKind {
    Normal,
    Generator,
    Async,
    AsyncGenerator,
}

/// A single parenthesized function expression covering the whole source.
fn single_function(src: &str) -> Option<std::rc::Rc<crate::ast::Function>> {
    let p = crate::parser::parse_script(src).ok()?;
    match p.body.as_slice() {
        [Stmt::Expr(Expr::Function(f))] => Some(f.clone()),
        _ => None,
    }
}

fn create_dynamic_function(vm: &mut Vm, a: &[Value], kind: DynKind) -> Result<Value, Abrupt> {
    let n = a.len();
    let mut params = vec![];
    for v in a.iter().take(n.saturating_sub(1)) {
        params.push(String::from_utf16_lossy(&vm.to_string(v)?));
    }
    let body = if n > 0 {
        String::from_utf16_lossy(&vm.to_string(&a[n - 1])?)
    } else {
        String::new()
    };
    let p = params.join(",");
    let prefix = match kind {
        DynKind::Normal => "function",
        DynKind::Generator => "function*",
        DynKind::Async => "async function",
        DynKind::AsyncGenerator => "async function*",
    };
    // Parameters and body must each parse on their own (no injection across the boundary).
    let params_ok = single_function(&format!("({prefix} anonymous({p}\n) {{}})")).is_some();
    let body_ok = single_function(&format!("({prefix} anonymous() {{\n{body}\n}})")).is_some();
    let source = format!("({prefix} anonymous({p}\n) {{\n{body}\n}})");
    let f = match (params_ok, body_ok, single_function(&source)) {
        (true, true, Some(f)) => f,
        _ => {
            // Report the real parse error when there is one.
            if let Err(e) = crate::parser::parse_script(&source) {
                return Err(parse_err(vm, e));
            }
            return Err(syntax_error(
                vm,
                "Invalid function parameters or body".into(),
            ));
        }
    };
    let code = crate::compiler::compile_dynamic_function(&f).map_err(|e| match e {
        crate::compiler::CompileError::SyntaxError(m) => syntax_error(vm, m),
        crate::compiler::CompileError::Unsupported(u) => {
            syntax_error(vm, format!("unsupported: {u}"))
        }
    })?;
    let g = vm.global;
    vm.run_eval_code(code, None, Value::Obj(g), Value::Undefined, None, None)
}

fn dyn_ctor(vm: &mut Vm, a: &[Value], kind: DynKind) -> Result<Value, Abrupt> {
    let r = create_dynamic_function(vm, a, kind)?;
    // GetPrototypeFromConstructor(newTarget, fallback) is applied by [[Construct]] when the
    // new target differs; a plain call keeps the kind's intrinsic prototype.
    Ok(r)
}

pub fn install(vm: &mut Vm) {
    let g = vm.global;
    let e = vm.define_native(g, "eval", indirect_eval, 1);
    vm.eval_fn = Some(e);

    // Function constructor (replaces the earlier stub).
    let fp = vm.intr.function_proto;
    let fc = vm.native(
        "Function",
        |vm, _, a| dyn_ctor(vm, a, DynKind::Normal),
        1,
        true,
    );
    vm.heap
        .get_mut(fc)
        .props
        .define(key("prototype"), Value::Obj(fp), 0);
    vm.heap
        .get_mut(fp)
        .props
        .define(key("constructor"), Value::Obj(fc), HIDDEN);
    vm.heap
        .get_mut(g)
        .props
        .define(key("Function"), Value::Obj(fc), HIDDEN);

    // %GeneratorFunction%
    let gfp = vm.intr.generator_function_proto;
    let gfc = vm.native(
        "GeneratorFunction",
        |vm, _, a| dyn_ctor(vm, a, DynKind::Generator),
        1,
        true,
    );
    vm.heap.get_mut(gfc).proto = Some(fc);
    vm.heap
        .get_mut(gfc)
        .props
        .define(key("prototype"), Value::Obj(gfp), 0);
    vm.heap
        .get_mut(gfp)
        .props
        .define(key("constructor"), Value::Obj(gfc), CONFIGURABLE);

    // %AsyncFunction% and %AsyncFunction.prototype%
    let afp = vm.alloc(Some(fp), Kind::Ordinary);
    vm.host_roots.push(afp);
    vm.async_function_proto = Some(afp);
    let tag = PKey::Y(vm.wks.to_string_tag.clone());
    vm.heap
        .get_mut(afp)
        .props
        .define(tag, js("AsyncFunction"), CONFIGURABLE);
    let afc = vm.native(
        "AsyncFunction",
        |vm, _, a| dyn_ctor(vm, a, DynKind::Async),
        1,
        true,
    );
    vm.heap.get_mut(afc).proto = Some(fc);
    vm.heap
        .get_mut(afc)
        .props
        .define(key("prototype"), Value::Obj(afp), 0);
    vm.heap
        .get_mut(afp)
        .props
        .define(key("constructor"), Value::Obj(afc), CONFIGURABLE);

    // %AsyncGeneratorFunction% (27.4.1); its prototype object comes from builtins_asyncgen.
    if let Some(agfp) = vm.async_generator_function_proto {
        let agfc = vm.native(
            "AsyncGeneratorFunction",
            |vm, _, a| dyn_ctor(vm, a, DynKind::AsyncGenerator),
            1,
            true,
        );
        vm.heap.get_mut(agfc).proto = Some(fc);
        vm.heap
            .get_mut(agfc)
            .props
            .define(key("prototype"), Value::Obj(agfp), 0);
        vm.heap
            .get_mut(agfp)
            .props
            .define(key("constructor"), Value::Obj(agfc), CONFIGURABLE);
    }
}
