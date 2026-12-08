//! Aeris independent ECMAScript engine (M3). Supported subset: docs/implementation-status.md.
//! Strings are sequences of UTF-16 code units (`JsStr`) so lone surrogates are representable.
#![forbid(unsafe_code)]

pub mod ast;
mod builtins;
pub mod compiler;
pub mod lexer;
pub mod parser;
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
        Err(compiler::CompileError::Unsupported(u)) => {
            return empty(Outcome::Unsupported(u.into()))
        }
    };
    let mut vm = vm::Vm::new(limits);
    let r = vm.run_script(code);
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

#[cfg(test)]
mod parser_tests;
#[cfg(test)]
mod vm_tests;
