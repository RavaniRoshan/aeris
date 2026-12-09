//! Aeris independent ECMAScript engine (M3). Supported subset: docs/implementation-status.md.
//! Strings are sequences of UTF-16 code units (`JsStr`) so lone surrogates are representable.
#![forbid(unsafe_code)]

pub mod ast;
pub mod bigint;
mod builtins;
pub mod builtins_array;
pub mod builtins_asyncgen;
pub mod builtins_bigint;
pub mod builtins_collections;
mod builtins_core;
pub mod builtins_date;
mod builtins_function;
mod builtins_gen;
pub mod builtins_iterator;
mod builtins_json;
pub mod builtins_promise;
pub mod builtins_proxy;
pub mod builtins_regexp;
pub mod builtins_typed;
pub mod compiler;
pub mod lexer;
pub mod modules;
pub mod parser;
pub mod props;
pub mod regexp;
pub mod value;
pub mod vm;

pub use vm::Limits;

/// ECMAScript String value: UTF-16 code units.
pub type JsStr = Vec<u16>;

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Normal,
    /// Uncaught exception, rendered with the engine's inspector (Errors as "Name: message").
    Threw(String),
    SyntaxError(String),
    Unsupported(String),
    /// Execution budget or heap limit reached; not catchable by script.
    Terminated(String),
}

#[derive(Debug, Clone, Default)]
pub struct Stats {
    pub collections: usize,
    pub live_objects: usize,
    pub peak_objects: usize,
}

#[derive(Debug, Clone)]
pub struct RunResult {
    pub output: Vec<String>,
    pub outcome: Outcome,
    pub stats: Stats,
}

/// Parse, compile and run a classic script in a fresh realm.
pub fn run_script(src: &str, limits: Limits) -> RunResult {
    run_script_with(src, limits, &|_| {})
}

/// Like `run_script`, letting the embedder install host globals into the fresh realm first.
pub fn run_script_with(src: &str, limits: Limits, setup: &dyn Fn(&mut vm::Vm)) -> RunResult {
    let empty = |outcome| RunResult {
        output: vec![],
        outcome,
        stats: Stats::default(),
    };
    let prog = match parser::parse_script(src) {
        Ok(p) => p,
        Err(parser::ParseError::SyntaxError(m, line)) => {
            return empty(Outcome::SyntaxError(format!("{m} (line {line})")))
        }
        Err(parser::ParseError::Unsupported(u)) => return empty(Outcome::Unsupported(u.into())),
        Err(parser::ParseError::LimitExceeded(l)) => {
            return empty(Outcome::Terminated(format!("parser limit: {l}")))
        }
    };
    let code = match compiler::compile_script(&prog) {
        Ok(c) => c,
        Err(compiler::CompileError::SyntaxError(m)) => return empty(Outcome::SyntaxError(m)),
        Err(compiler::CompileError::Unsupported(u)) => {
            return empty(Outcome::Unsupported(u.into()))
        }
    };
    let mut vm = vm::Vm::new(limits);
    setup(&mut vm);
    let r = vm
        .run_script(code)
        .and_then(|_| builtins_promise::run_jobs(&mut vm).map(|_| vm::Value::Undefined));
    let outcome = match r {
        Ok(_) => Outcome::Normal,
        Err(vm::Abrupt::Throw(v)) => {
            let mut seen = vec![];
            Outcome::Threw(builtins::inspect(&mut vm, &v, 0, true, &mut seen))
        }
        Err(vm::Abrupt::Terminate(m)) => Outcome::Terminated(m),
    };
    let (collections, live, peak) = vm.stats();
    RunResult {
        output: std::mem::take(&mut vm.output),
        outcome,
        stats: Stats {
            collections,
            live_objects: live,
            peak_objects: peak,
        },
    }
}

/// Run module code: `prelude` (classic script, e.g. a test harness) first, then the module
/// graph rooted at `url` (whose source is `src`), loading imports through `host`.
pub fn run_module_with(
    prelude: &str,
    url: &str,
    src: &str,
    limits: Limits,
    setup: &dyn Fn(&mut vm::Vm),
    host: Box<dyn modules::ModuleHost>,
) -> RunResult {
    let empty = |outcome| RunResult {
        output: vec![],
        outcome,
        stats: Stats::default(),
    };
    // Root module early errors are parse-phase SyntaxErrors.
    match parser::parse_module(src) {
        Ok(m) => {
            if let Err(e) = compiler::compile_module(&m) {
                return empty(match e {
                    compiler::CompileError::SyntaxError(m) => Outcome::SyntaxError(m),
                    compiler::CompileError::Unsupported(u) => Outcome::Unsupported(u.into()),
                });
            }
        }
        Err(parser::ParseError::SyntaxError(m, line)) => {
            return empty(Outcome::SyntaxError(format!("{m} (line {line})")))
        }
        Err(parser::ParseError::Unsupported(u)) => return empty(Outcome::Unsupported(u.into())),
        Err(parser::ParseError::LimitExceeded(l)) => {
            return empty(Outcome::Terminated(format!("parser limit: {l}")))
        }
    }
    let pre = match compile(prelude) {
        Ok(c) => c,
        Err(o) => return empty(o),
    };
    let mut vm = vm::Vm::new(limits);
    setup(&mut vm);
    vm.module_host = Some(host);
    vm.module_base = url.to_string();
    let r = vm
        .run_script(pre)
        .and_then(|_| modules::run_module(&mut vm, url, Some(src.to_string())).map(|_| ()))
        .and_then(|_| builtins_promise::run_jobs(&mut vm));
    let outcome = match r {
        Ok(_) => Outcome::Normal,
        Err(vm::Abrupt::Throw(vm::Value::Str(s)))
            if vm::rust_string(&s).starts_with("%unsupported%") =>
        {
            Outcome::Unsupported(vm::rust_string(&s)["%unsupported%".len()..].to_string())
        }
        Err(vm::Abrupt::Throw(v)) => {
            let mut seen = vec![];
            Outcome::Threw(builtins::inspect(&mut vm, &v, 0, true, &mut seen))
        }
        Err(vm::Abrupt::Terminate(m)) => Outcome::Terminated(m),
    };
    let (collections, live, peak) = vm.stats();
    RunResult {
        output: std::mem::take(&mut vm.output),
        outcome,
        stats: Stats {
            collections,
            live_objects: live,
            peak_objects: peak,
        },
    }
}

/// Compile a classic script. Errors are reported as an `Outcome`.
pub fn compile(src: &str) -> Result<std::rc::Rc<compiler::FuncCode>, Outcome> {
    let prog = match parser::parse_script(src) {
        Ok(p) => p,
        Err(parser::ParseError::SyntaxError(m, line)) => {
            return Err(Outcome::SyntaxError(format!("{m} (line {line})")))
        }
        Err(parser::ParseError::Unsupported(u)) => return Err(Outcome::Unsupported(u.into())),
        Err(parser::ParseError::LimitExceeded(l)) => {
            return Err(Outcome::Terminated(format!("parser limit: {l}")))
        }
    };
    compiler::compile_script(&prog).map_err(|e| match e {
        compiler::CompileError::Unsupported(u) => Outcome::Unsupported(u.into()),
        compiler::CompileError::SyntaxError(m) => Outcome::SyntaxError(m),
    })
}

/// Run a classic script in an existing realm (embedders: one realm, many scripts).
/// Scripts share the realm's global environment (global object + global lexical bindings).
pub fn eval_in(vm: &mut vm::Vm, src: &str) -> Outcome {
    let code = match compile(src) {
        Ok(c) => c,
        Err(o) => return o,
    };
    match vm
        .run_script(code)
        .and_then(|_| builtins_promise::run_jobs(vm).map(|_| vm::Value::Undefined))
    {
        Ok(_) => Outcome::Normal,
        Err(vm::Abrupt::Throw(v)) => Outcome::Threw(inspect(vm, &v)),
        Err(vm::Abrupt::Terminate(m)) => Outcome::Terminated(m),
    }
}

/// Render a value the way console.log does (Errors as "Name: message").
pub fn inspect(vm: &mut vm::Vm, v: &vm::Value) -> String {
    let mut seen = vec![];
    builtins::inspect(vm, v, 0, true, &mut seen)
}

#[cfg(test)]
mod parser_tests;
#[cfg(test)]
mod vm_tests;
