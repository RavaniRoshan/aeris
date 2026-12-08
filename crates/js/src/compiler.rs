//! AST -> stack bytecode. Identifiers are resolved statically to (env depth, slot) or the global
//! object. Every scope that declares bindings materializes a heap environment at runtime
//! (simple and closure-correct; optimizing non-captured locals onto the stack is future work).
use crate::ast::*;
use crate::JsStr;
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Bin {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Exp,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    UShr,
    Eq,
    Ne,
    StrictEq,
    StrictNe,
    Lt,
    Gt,
    Le,
    Ge,
    InstanceOf,
    In,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Op {
    Const(u32),
    Undef,
    Null,
    Bool(bool),
    Pop,
    Dup,
    Dup2,
    Swap,
    /// a b c -> c a b
    Rot3,
    /// a b c d -> d a b c
    Rot4,
    GetEnv(u16, u16),
    /// Assign (TDZ-checked); leaves value.
    SetEnv(u16, u16),
    /// Initialize binding; pops.
    InitEnv(u16, u16),
    GetGlobal(u32),
    SetGlobal(u32),
    TypeofGlobal(u32),
    DeclareGlobalVar(u32),
    PushEnv(u16),
    PopEnv,
    /// Replace the current env with a copy (per-iteration bindings of `for (let ...)`).
    CopyEnv,
    GetProp(u32),
    SetProp(u32),
    GetIndex,
    SetIndex,
    DeleteProp(u32),
    DeleteIndex,
    Bin(Bin),
    Neg,
    Plus,
    Not,
    BitNot,
    Typeof,
    ToNumeric,
    ToStr,
    ToKey,
    Jump(u32),
    JumpIfFalse(u32),
    JumpIfTrue(u32),
    JumpIfFalseKeep(u32),
    JumpIfTrueKeep(u32),
    JumpIfNotNullishKeep(u32),
    /// argc, description const index (for "x is not a function")
    Call(u16, u32),
    New(u16, u32),
    Return,
    Throw,
    EnterTry(u32),
    LeaveTry,
    Closure(u32),
    Array(u32),
    Hole,
    Object,
    DefineField(u32),
    DefineIndexed,
    /// [obj fn] -> [obj]; true = getter
    DefineAccessor(u32, bool),
    /// [obj key fn] -> [obj]
    DefineAccessorIndexed(bool),
    This,
    Callee,
    ThrowConstAssign(u32),
}

#[derive(Debug)]
pub struct Code {
    pub ops: Vec<Op>,
    pub consts: Vec<JsStr>,
    pub nums: Vec<f64>,
    pub functions: Vec<Rc<FuncCode>>,
    pub lines: Vec<u32>,
    /// Binding name (const index) for env access instructions, for TDZ error messages.
    pub env_names: HashMap<usize, u32>,
}

#[derive(Debug)]
pub struct FuncCode {
    pub name: String,
    pub nparams: usize,
    pub nslots: usize,
    pub arrow: bool,
    pub strict: bool,
    /// Slot holding the function itself (named function expressions), if any.
    pub self_slot: Option<usize>,
    /// Slots that start uninitialized (let/const): reading them before initialization throws.
    pub tdz_slots: Vec<u16>,
    pub code: Code,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CompileError {
    Unsupported(&'static str),
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Var,
    Let,
    Const,
}

struct Scope {
    names: HashMap<String, (u16, Kind)>,
    env: bool,
}

enum Unwind {
    Env,
    Try(Option<Vec<Stmt>>),
}

struct LoopCtx {
    breaks: Vec<usize>,
    continues: Vec<usize>,
    unwind_height: usize,
    is_switch: bool,
}

struct Fn {
    code: Code,
    scopes: Vec<Scope>,
    unwind: Vec<Unwind>,
    loops: Vec<LoopCtx>,
    arrow: bool,
    is_script: bool,
}

pub struct Compiler {
    fns: Vec<Fn>,
}

type CResult<T> = Result<T, CompileError>;

fn s16(s: &str) -> JsStr {
    s.encode_utf16().collect()
}

/// Names declared with `var` (and function declarations nested in blocks are lexical, not
/// collected here) in a function body, not descending into nested functions.
fn collect_vars(stmts: &[Stmt], out: &mut Vec<String>) {
    for s in stmts {
        match s {
            Stmt::Var(VarKind::Var, ds) => out.extend(ds.iter().map(|(n, _)| n.clone())),
            Stmt::If(_, a, b) => {
                collect_vars(std::slice::from_ref(a), out);
                if let Some(b) = b {
                    collect_vars(std::slice::from_ref(b), out);
                }
            }
            Stmt::While(_, b) | Stmt::DoWhile(b, _) => collect_vars(std::slice::from_ref(b), out),
            Stmt::For { init, body, .. } => {
                if let Some(i) = init {
                    collect_vars(std::slice::from_ref(i), out);
                }
                collect_vars(std::slice::from_ref(body), out);
            }
            Stmt::Try {
                block,
                handler,
                finalizer,
                ..
            } => {
                collect_vars(block, out);
                if let Some(h) = handler {
                    collect_vars(h, out);
                }
                if let Some(f) = finalizer {
                    collect_vars(f, out);
                }
            }
            Stmt::Switch(_, cases) => {
                for (_, b) in cases {
                    collect_vars(b, out);
                }
            }
            Stmt::Block(b) => collect_vars(b, out),
            _ => {}
        }
    }
}

/// Lexical declarations directly in a statement list (let/const/function).
fn lexical_decls(stmts: &[Stmt], fn_as_lexical: bool) -> Vec<(String, Kind)> {
    let mut out = vec![];
    for s in stmts {
        match s {
            Stmt::Var(VarKind::Let, ds) => {
                out.extend(ds.iter().map(|(n, _)| (n.clone(), Kind::Let)))
            }
            Stmt::Var(VarKind::Const, ds) => {
                out.extend(ds.iter().map(|(n, _)| (n.clone(), Kind::Const)))
            }
            Stmt::Function(f) if fn_as_lexical => out.push((f.name.clone().unwrap(), Kind::Let)),
            _ => {}
        }
    }
    out
}

fn describe(e: &Expr) -> String {
    match e {
        Expr::Ident(n) => n.clone(),
        Expr::Member(o, p) => format!("{}.{p}", describe(o)),
        Expr::Index(o, _) => format!("{}[...]", describe(o)),
        Expr::Str(s) => format!("\"{}\"", String::from_utf16_lossy(s)),
        Expr::Num(n) => crate::value::number_to_string(*n),
        Expr::Call(f, _) => format!("{}(...)", describe(f)),
        Expr::This => "this".into(),
        _ => "expression".into(),
    }
}

impl Fn {
    fn new(arrow: bool, is_script: bool) -> Self {
        Fn {
            code: Code {
                ops: vec![],
                consts: vec![],
                nums: vec![],
                functions: vec![],
                lines: vec![],
                env_names: HashMap::new(),
            },
            scopes: vec![],
            unwind: vec![],
            loops: vec![],
            arrow,
            is_script,
        }
    }
}

pub fn compile_script(p: &Program) -> CResult<Rc<FuncCode>> {
    let mut c = Compiler {
        fns: vec![Fn::new(false, true)],
    };
    // Script scope: let/const live in a script environment; var/function on the global object.
    let lex = lexical_decls(&p.body, false);
    let mut names = HashMap::new();
    for (i, (n, k)) in lex.iter().enumerate() {
        names.insert(n.clone(), (i as u16, *k));
    }
    let n = lex.len() as u16;
    c.f().scopes.push(Scope { names, env: true });
    let mut vars = vec![];
    collect_vars(&p.body, &mut vars);
    for v in vars {
        let k = c.konst(&v);
        c.emit(Op::DeclareGlobalVar(k));
    }
    for s in &p.body {
        if let Stmt::Function(f) = s {
            let idx = c.function(f)?;
            let k = c.konst(f.name.as_deref().unwrap());
            // CreateGlobalFunctionBinding: declare first, so strict code does not throw.
            c.emit(Op::DeclareGlobalVar(k));
            c.emit(Op::Closure(idx));
            c.emit(Op::SetGlobal(k));
            c.emit(Op::Pop);
        }
    }
    c.stmts(&p.body)?;
    c.emit(Op::Undef);
    c.emit(Op::Return);
    let f = c.fns.pop().unwrap();
    Ok(Rc::new(FuncCode {
        name: "<script>".into(),
        nparams: 0,
        nslots: n as usize,
        arrow: false,
        strict: p.strict,
        self_slot: None,
        tdz_slots: (0..n).collect(),
        code: f.code,
    }))
}

impl Compiler {
    fn f(&mut self) -> &mut Fn {
        self.fns.last_mut().unwrap()
    }
    fn emit(&mut self, op: Op) -> usize {
        let f = self.f();
        f.code.ops.push(op);
        f.code.ops.len() - 1
    }
    fn here(&mut self) -> u32 {
        self.f().code.ops.len() as u32
    }
    fn patch(&mut self, at: usize, target: u32) {
        let op = &mut self.f().code.ops[at];
        *op = match *op {
            Op::Jump(_) => Op::Jump(target),
            Op::JumpIfFalse(_) => Op::JumpIfFalse(target),
            Op::JumpIfTrue(_) => Op::JumpIfTrue(target),
            Op::JumpIfFalseKeep(_) => Op::JumpIfFalseKeep(target),
            Op::JumpIfTrueKeep(_) => Op::JumpIfTrueKeep(target),
            Op::JumpIfNotNullishKeep(_) => Op::JumpIfNotNullishKeep(target),
            Op::EnterTry(_) => Op::EnterTry(target),
            o => o,
        };
    }
    fn konst(&mut self, s: &str) -> u32 {
        self.konst16(s16(s))
    }
    fn konst16(&mut self, s: JsStr) -> u32 {
        let consts = &mut self.f().code.consts;
        if let Some(i) = consts.iter().position(|c| *c == s) {
            return i as u32;
        }
        consts.push(s);
        (consts.len() - 1) as u32
    }
    fn num(&mut self, n: f64) -> u32 {
        // Numbers share the const index space via a separate table; encoded as high-bit set.
        let nums = &mut self.f().code.nums;
        if let Some(i) = nums.iter().position(|x| x.to_bits() == n.to_bits()) {
            return i as u32 | 0x8000_0000;
        }
        nums.push(n);
        (nums.len() - 1) as u32 | 0x8000_0000
    }

    // ----- scopes -----
    fn push_block_scope(&mut self, decls: Vec<(String, Kind)>) -> bool {
        if decls.is_empty() {
            self.f().scopes.push(Scope {
                names: HashMap::new(),
                env: false,
            });
            return false;
        }
        let mut names = HashMap::new();
        for (i, (n, k)) in decls.iter().enumerate() {
            names.insert(n.clone(), (i as u16, *k));
        }
        let n = decls.len() as u16;
        self.f().scopes.push(Scope { names, env: true });
        self.emit(Op::PushEnv(n));
        self.f().unwind.push(Unwind::Env);
        true
    }
    fn pop_block_scope(&mut self) {
        let s = self.f().scopes.pop().unwrap();
        if s.env {
            self.emit(Op::PopEnv);
            self.f().unwind.pop();
        }
    }

    /// Resolve a name: Some((depth, slot, kind)) or None for global.
    fn resolve(&self, name: &str) -> Option<(u16, u16, Kind)> {
        let mut depth = 0u16;
        for f in self.fns.iter().rev() {
            for s in f.scopes.iter().rev() {
                if let Some((slot, k)) = s.names.get(name) {
                    return Some((depth, *slot, *k));
                }
                if s.env {
                    depth += 1;
                }
            }
        }
        None
    }

    fn arguments_check(&self, name: &str) -> CResult<()> {
        if name == "arguments" && self.resolve(name).is_none() {
            // Inside any non-arrow function (or an arrow nested in one) `arguments` is the
            // arguments object, which is not implemented.
            if self.fns.iter().any(|f| !f.is_script && !f.arrow) {
                return Err(CompileError::Unsupported("arguments object"));
            }
        }
        Ok(())
    }

    fn get_var(&mut self, name: &str) -> CResult<()> {
        self.arguments_check(name)?;
        match self.resolve(name) {
            Some((d, s, _)) => {
                let k = self.konst(name);
                let at = self.emit(Op::GetEnv(d, s));
                self.f().code.env_names.insert(at, k);
                at
            }
            None => {
                let k = self.konst(name);
                self.emit(Op::GetGlobal(k))
            }
        };
        Ok(())
    }
    /// Value to assign is on the stack; leaves it.
    fn set_var(&mut self, name: &str) -> CResult<()> {
        self.arguments_check(name)?;
        match self.resolve(name) {
            Some((_, _, Kind::Const)) => {
                let k = self.konst(name);
                self.emit(Op::ThrowConstAssign(k))
            }
            Some((d, s, _)) => {
                let k = self.konst(name);
                let at = self.emit(Op::SetEnv(d, s));
                self.f().code.env_names.insert(at, k);
                at
            }
            None => {
                let k = self.konst(name);
                self.emit(Op::SetGlobal(k))
            }
        };
        Ok(())
    }
    fn init_var(&mut self, name: &str) -> CResult<()> {
        match self.resolve(name) {
            Some((d, s, _)) => {
                self.emit(Op::InitEnv(d, s));
            }
            None => {
                let k = self.konst(name);
                self.emit(Op::SetGlobal(k));
                self.emit(Op::Pop);
            }
        }
        Ok(())
    }

    // ----- functions -----
    fn function(&mut self, f: &Function) -> CResult<u32> {
        let mut fnc = Fn::new(f.arrow, false);
        // Function environment: params, vars, top-level functions and lexical declarations.
        let mut names: HashMap<String, (u16, Kind)> = HashMap::new();
        let mut order: Vec<String> = vec![];
        let add = |n: &str,
                   k: Kind,
                   names: &mut HashMap<String, (u16, Kind)>,
                   order: &mut Vec<String>| {
            if let Some(e) = names.get_mut(n) {
                if k != Kind::Var {
                    e.1 = k;
                }
                return;
            }
            names.insert(n.to_string(), (order.len() as u16, k));
            order.push(n.to_string());
        };
        for (p, _) in &f.params {
            add(p, Kind::Var, &mut names, &mut order);
        }
        let nparams = order.len();
        let mut vars = vec![];
        collect_vars(&f.body, &mut vars);
        for v in &vars {
            add(v, Kind::Var, &mut names, &mut order);
        }
        for s in &f.body {
            if let Stmt::Function(g) = s {
                add(
                    g.name.as_deref().unwrap(),
                    Kind::Var,
                    &mut names,
                    &mut order,
                );
            }
        }
        for (n, k) in lexical_decls(&f.body, false) {
            add(&n, k, &mut names, &mut order);
        }
        let self_slot = match &f.name {
            Some(n) if f.binds_self && !names.contains_key(n) => {
                add(n, Kind::Var, &mut names, &mut order);
                Some(order.len() - 1)
            }
            _ => None,
        };
        let nslots = order.len();
        let mut tdz_slots: Vec<u16> = names
            .values()
            .filter(|(_, k)| *k != Kind::Var)
            .map(|(s, _)| *s)
            .collect();
        tdz_slots.sort();
        fnc.scopes.push(Scope { names, env: true });
        self.fns.push(fnc);
        // Default parameter values.
        for (i, (_, d)) in f.params.iter().enumerate() {
            if let Some(d) = d {
                self.emit(Op::GetEnv(0, i as u16));
                self.emit(Op::Undef);
                self.emit(Op::Bin(Bin::StrictEq));
                let j = self.emit(Op::JumpIfFalse(0));
                self.expr(d)?;
                self.emit(Op::InitEnv(0, i as u16));
                let h = self.here();
                self.patch(j, h);
            }
        }
        for s in &f.body {
            if let Stmt::Function(g) = s {
                let idx = self.function(g)?;
                self.emit(Op::Closure(idx));
                self.init_var(g.name.as_deref().unwrap())?;
            }
        }
        self.stmts(&f.body)?;
        self.emit(Op::Undef);
        self.emit(Op::Return);
        let done = self.fns.pop().unwrap();
        let fc = FuncCode {
            name: f.name.clone().unwrap_or_default(),
            nparams,
            nslots,
            arrow: f.arrow,
            strict: f.strict,
            self_slot,
            tdz_slots,
            code: done.code,
        };
        let funcs = &mut self.f().code.functions;
        funcs.push(Rc::new(fc));
        Ok((funcs.len() - 1) as u32)
    }

    // ----- statements -----
    fn stmts(&mut self, ss: &[Stmt]) -> CResult<()> {
        for s in ss {
            self.stmt(s)?;
        }
        Ok(())
    }

    /// Emit unwinding (PopEnv / LeaveTry + inline finally) down to `height`.
    fn unwind_to(&mut self, height: usize) -> CResult<()> {
        let mut i = self.f().unwind.len();
        while i > height {
            i -= 1;
            match &self.f().unwind[i] {
                Unwind::Env => {
                    self.emit(Op::PopEnv);
                }
                Unwind::Try(fin) => {
                    let fin = fin.clone();
                    self.emit(Op::LeaveTry);
                    if let Some(fin) = fin {
                        // Compile the finally body with the unwind stack truncated below this try.
                        let saved: Vec<Unwind> = self.f().unwind.drain(i..).collect();
                        let r = self.block_stmts(&fin);
                        self.f().unwind.extend(saved);
                        r?;
                    }
                }
            }
        }
        Ok(())
    }

    fn block_stmts(&mut self, b: &[Stmt]) -> CResult<()> {
        self.push_block_scope(lexical_decls(b, true));
        for s in b {
            if let Stmt::Function(g) = s {
                let idx = self.function(g)?;
                self.emit(Op::Closure(idx));
                self.init_var(g.name.as_deref().unwrap())?;
            }
        }
        for s in b {
            self.stmt(s)?;
        }
        self.pop_block_scope();
        Ok(())
    }

    fn stmt(&mut self, s: &Stmt) -> CResult<()> {
        let at_fn_top = self.f().scopes.len() == 1;
        match s {
            Stmt::Empty => {}
            Stmt::Expr(e) => {
                self.expr(e)?;
                self.emit(Op::Pop);
            }
            Stmt::Var(kind, ds) => {
                for (n, init) in ds {
                    match (kind, init) {
                        (VarKind::Var, None) => {}
                        (VarKind::Var, Some(e)) => {
                            self.expr(e)?;
                            self.set_var(n)?;
                            self.emit(Op::Pop);
                        }
                        (_, init) => {
                            match init {
                                Some(e) => self.expr(e)?,
                                None => {
                                    self.emit(Op::Undef);
                                }
                            }
                            self.init_var(n)?;
                        }
                    }
                }
            }
            Stmt::Function(_) => {
                // Hoisted at function/block entry. Top-level script functions are hoisted too.
                let _ = at_fn_top;
            }
            Stmt::Block(b) => self.block_stmts(b)?,
            Stmt::If(c, t, e) => {
                self.expr(c)?;
                let j = self.emit(Op::JumpIfFalse(0));
                self.stmt(t)?;
                if let Some(e) = e {
                    let j2 = self.emit(Op::Jump(0));
                    let h = self.here();
                    self.patch(j, h);
                    self.stmt(e)?;
                    let h = self.here();
                    self.patch(j2, h);
                } else {
                    let h = self.here();
                    self.patch(j, h);
                }
            }
            Stmt::While(c, b) => {
                let start = self.here();
                self.expr(c)?;
                let exit = self.emit(Op::JumpIfFalse(0));
                self.loop_body(b, start)?;
                self.emit(Op::Jump(start));
                let end = self.here();
                self.patch(exit, end);
                self.finish_loop(end);
            }
            Stmt::DoWhile(b, c) => {
                let start = self.here();
                let h = self.f().unwind.len();
                self.f().loops.push(LoopCtx {
                    breaks: vec![],
                    continues: vec![],
                    unwind_height: h,
                    is_switch: false,
                });
                self.stmt(b)?;
                let cont = self.here();
                for p in std::mem::take(&mut self.f().loops.last_mut().unwrap().continues) {
                    self.patch(p, cont);
                }
                self.expr(c)?;
                self.emit(Op::JumpIfTrue(start));
                let end = self.here();
                self.finish_loop(end);
            }
            Stmt::For {
                init,
                test,
                update,
                body,
            } => {
                let decls = match init.as_deref() {
                    Some(Stmt::Var(VarKind::Let, ds)) => {
                        ds.iter().map(|(n, _)| (n.clone(), Kind::Let)).collect()
                    }
                    Some(Stmt::Var(VarKind::Const, ds)) => {
                        ds.iter().map(|(n, _)| (n.clone(), Kind::Const)).collect()
                    }
                    _ => vec![],
                };
                let per_iter = !decls.is_empty();
                self.push_block_scope(decls);
                if let Some(i) = init {
                    self.stmt(i)?;
                }
                let start = self.here();
                let exit = match test {
                    Some(t) => {
                        self.expr(t)?;
                        Some(self.emit(Op::JumpIfFalse(0)))
                    }
                    None => None,
                };
                let h = self.f().unwind.len();
                self.f().loops.push(LoopCtx {
                    breaks: vec![],
                    continues: vec![],
                    unwind_height: h,
                    is_switch: false,
                });
                self.stmt(body)?;
                let cont = self.here();
                for p in std::mem::take(&mut self.f().loops.last_mut().unwrap().continues) {
                    self.patch(p, cont);
                }
                if per_iter {
                    self.emit(Op::CopyEnv);
                }
                if let Some(u) = update {
                    self.expr(u)?;
                    self.emit(Op::Pop);
                }
                self.emit(Op::Jump(start));
                let end = self.here();
                if let Some(e) = exit {
                    self.patch(e, end);
                }
                self.finish_loop(end);
                self.pop_block_scope();
            }
            Stmt::Break => {
                let (h, _) = self.loop_target(false);
                self.unwind_to(h)?;
                let j = self.emit(Op::Jump(0));
                let l = self.f().loops.last_mut().unwrap();
                l.breaks.push(j);
            }
            Stmt::Continue => {
                let (h, idx) = self.loop_target(true);
                self.unwind_to(h)?;
                let j = self.emit(Op::Jump(0));
                self.f().loops[idx].continues.push(j);
            }
            Stmt::Return(v) => {
                match v {
                    Some(v) => self.expr(v)?,
                    None => {
                        self.emit(Op::Undef);
                    }
                }
                self.unwind_to(0)?;
                self.emit(Op::Return);
            }
            Stmt::Throw(v) => {
                self.expr(v)?;
                self.emit(Op::Throw);
            }
            Stmt::Try {
                block,
                param,
                handler,
                finalizer,
            } => self.try_stmt(block, param, handler, finalizer)?,
            Stmt::Switch(d, cases) => {
                self.expr(d)?;
                let all: Vec<Stmt> = cases.iter().flat_map(|(_, b)| b.clone()).collect();
                self.push_block_scope(lexical_decls(&all, true));
                for s in &all {
                    if let Stmt::Function(g) = s {
                        let idx = self.function(g)?;
                        self.emit(Op::Closure(idx));
                        self.init_var(g.name.as_deref().unwrap())?;
                    }
                }
                // Note: the discriminant was evaluated before the env push; keep it on the stack.
                let mut jumps = vec![];
                for (t, _) in cases {
                    if let Some(t) = t {
                        self.emit(Op::Dup);
                        self.expr(t)?;
                        self.emit(Op::Bin(Bin::StrictEq));
                        let skip = self.emit(Op::JumpIfFalse(0));
                        self.emit(Op::Pop);
                        jumps.push(Some(self.emit(Op::Jump(0))));
                        let h = self.here();
                        self.patch(skip, h);
                    } else {
                        jumps.push(None);
                    }
                }
                self.emit(Op::Pop);
                let to_default = self.emit(Op::Jump(0));
                let h = self.f().unwind.len();
                self.f().loops.push(LoopCtx {
                    breaks: vec![],
                    continues: vec![],
                    unwind_height: h,
                    is_switch: true,
                });
                let mut default_target = None;
                for (i, (t, b)) in cases.iter().enumerate() {
                    let h = self.here();
                    match jumps[i] {
                        Some(j) => self.patch(j, h),
                        None => default_target = Some(h),
                    }
                    let _ = t;
                    for s in b {
                        self.stmt(s)?;
                    }
                }
                let end = self.here();
                self.patch(to_default, default_target.unwrap_or(end));
                self.finish_loop(end);
                self.pop_block_scope();
            }
        }
        Ok(())
    }

    fn loop_body(&mut self, b: &Stmt, cont: u32) -> CResult<()> {
        let h = self.f().unwind.len();
        self.f().loops.push(LoopCtx {
            breaks: vec![],
            continues: vec![],
            unwind_height: h,
            is_switch: false,
        });
        self.stmt(b)?;
        for p in std::mem::take(&mut self.f().loops.last_mut().unwrap().continues) {
            self.patch(p, cont);
        }
        Ok(())
    }

    fn finish_loop(&mut self, end: u32) {
        let l = self.f().loops.pop().unwrap();
        for p in l.breaks {
            self.patch(p, end);
        }
    }

    /// Returns (unwind height, loop index) of the innermost break/continue target.
    fn loop_target(&mut self, cont: bool) -> (usize, usize) {
        let loops = &self.f().loops;
        for (i, l) in loops.iter().enumerate().rev() {
            if !cont || !l.is_switch {
                return (l.unwind_height, i);
            }
        }
        unreachable!("parser rejects break/continue outside loops")
    }

    fn try_stmt(
        &mut self,
        block: &[Stmt],
        param: &Option<String>,
        handler: &Option<Vec<Stmt>>,
        fin: &Option<Vec<Stmt>>,
    ) -> CResult<()> {
        let enter = self.emit(Op::EnterTry(0));
        self.f().unwind.push(Unwind::Try(fin.clone()));
        self.block_stmts(block)?;
        self.f().unwind.pop();
        self.emit(Op::LeaveTry);
        if let Some(f) = fin {
            self.block_stmts(f)?;
        }
        let mut ends = vec![self.emit(Op::Jump(0))];
        let catch_at = self.here();
        self.patch(enter, catch_at);
        match handler {
            Some(h) => {
                let inner = if fin.is_some() {
                    let e = self.emit(Op::EnterTry(0));
                    self.f().unwind.push(Unwind::Try(fin.clone()));
                    Some(e)
                } else {
                    None
                };
                match param {
                    Some(p) => {
                        self.push_block_scope(vec![(p.clone(), Kind::Let)]);
                        self.emit(Op::InitEnv(0, 0));
                        self.block_stmts(h)?;
                        self.pop_block_scope();
                    }
                    None => {
                        self.emit(Op::Pop);
                        self.block_stmts(h)?;
                    }
                }
                if let Some(e) = inner {
                    self.f().unwind.pop();
                    self.emit(Op::LeaveTry);
                    if let Some(f) = fin {
                        self.block_stmts(f)?;
                    }
                    ends.push(self.emit(Op::Jump(0)));
                    let h = self.here();
                    self.patch(e, h);
                    if let Some(f) = fin {
                        self.block_stmts(f)?;
                    }
                    self.emit(Op::Throw);
                }
            }
            None => {
                if let Some(f) = fin {
                    self.block_stmts(f)?;
                }
                self.emit(Op::Throw);
            }
        }
        let end = self.here();
        for e in ends {
            self.patch(e, end);
        }
        Ok(())
    }

    // ----- expressions -----
    fn expr(&mut self, e: &Expr) -> CResult<()> {
        match e {
            Expr::Num(n) => {
                let k = self.num(*n);
                self.emit(Op::Const(k));
            }
            Expr::Str(s) => {
                let k = self.konst16(s.clone());
                self.emit(Op::Const(k));
            }
            Expr::Template(q, xs) => {
                let k = self.konst16(q[0].clone());
                self.emit(Op::Const(k));
                for (i, x) in xs.iter().enumerate() {
                    self.expr(x)?;
                    self.emit(Op::ToStr);
                    self.emit(Op::Bin(Bin::Add));
                    let k = self.konst16(q[i + 1].clone());
                    self.emit(Op::Const(k));
                    self.emit(Op::Bin(Bin::Add));
                }
            }
            Expr::Bool(b) => {
                self.emit(Op::Bool(*b));
            }
            Expr::Null => {
                self.emit(Op::Null);
            }
            Expr::Ident(n) => self.get_var(n)?,
            Expr::This => {
                self.emit(Op::This);
            }
            Expr::Array(xs) => {
                for x in xs {
                    match x {
                        Some(x) => self.expr(x)?,
                        None => {
                            self.emit(Op::Hole);
                        }
                    }
                }
                self.emit(Op::Array(xs.len() as u32));
            }
            Expr::Object(ps) => {
                self.emit(Op::Object);
                for p in ps {
                    let getter = p.kind == PropKind::Get;
                    match (&p.key, p.kind) {
                        (PropKey::Named(k), PropKind::Init) => {
                            self.expr(&p.value)?;
                            let k = self.konst16(k.clone());
                            self.emit(Op::DefineField(k));
                        }
                        (PropKey::Named(k), _) => {
                            self.expr(&p.value)?;
                            let k = self.konst16(k.clone());
                            self.emit(Op::DefineAccessor(k, getter));
                        }
                        (PropKey::Computed(k), kind) => {
                            self.expr(k)?;
                            self.emit(Op::ToKey);
                            self.expr(&p.value)?;
                            self.emit(if kind == PropKind::Init {
                                Op::DefineIndexed
                            } else {
                                Op::DefineAccessorIndexed(getter)
                            });
                        }
                    }
                }
            }
            Expr::Function(f) => {
                let idx = self.function(f)?;
                self.emit(Op::Closure(idx));
            }
            Expr::Unary(op, a) => match *op {
                "typeof" => {
                    if let Expr::Ident(n) = &**a {
                        if self.resolve(n).is_none() {
                            self.arguments_check(n)?;
                            let k = self.konst(n);
                            self.emit(Op::TypeofGlobal(k));
                            return Ok(());
                        }
                    }
                    self.expr(a)?;
                    self.emit(Op::Typeof);
                }
                "delete" => match &**a {
                    Expr::Member(o, p) => {
                        self.expr(o)?;
                        let k = self.konst(p);
                        self.emit(Op::DeleteProp(k));
                    }
                    Expr::Index(o, k) => {
                        self.expr(o)?;
                        self.expr(k)?;
                        self.emit(Op::DeleteIndex);
                    }
                    Expr::Ident(_) => {
                        self.emit(Op::Bool(false));
                    }
                    x => {
                        self.expr(x)?;
                        self.emit(Op::Pop);
                        self.emit(Op::Bool(true));
                    }
                },
                "void" => {
                    self.expr(a)?;
                    self.emit(Op::Pop);
                    self.emit(Op::Undef);
                }
                op => {
                    self.expr(a)?;
                    self.emit(match op {
                        "-" => Op::Neg,
                        "+" => Op::Plus,
                        "!" => Op::Not,
                        _ => Op::BitNot,
                    });
                }
            },
            Expr::Update { op, prefix, target } => {
                let bin = if *op == "++" { Bin::Add } else { Bin::Sub };
                let one = self.num(1.0);
                match &**target {
                    Expr::Ident(n) => {
                        self.get_var(n)?;
                        self.emit(Op::ToNumeric);
                        if !prefix {
                            self.emit(Op::Dup);
                        }
                        self.emit(Op::Const(one));
                        self.emit(Op::Bin(bin));
                        self.set_var(n)?;
                        if !prefix {
                            self.emit(Op::Pop);
                        }
                    }
                    Expr::Member(o, p) => {
                        self.expr(o)?;
                        self.emit(Op::Dup);
                        let k = self.konst(p);
                        self.emit(Op::GetProp(k));
                        self.emit(Op::ToNumeric);
                        if !prefix {
                            self.emit(Op::Dup);
                            self.emit(Op::Rot3);
                        }
                        self.emit(Op::Const(one));
                        self.emit(Op::Bin(bin));
                        self.emit(Op::SetProp(k));
                        if !prefix {
                            self.emit(Op::Pop);
                        }
                    }
                    Expr::Index(o, i) => {
                        self.expr(o)?;
                        self.expr(i)?;
                        self.emit(Op::ToKey);
                        self.emit(Op::Dup2);
                        self.emit(Op::GetIndex);
                        self.emit(Op::ToNumeric);
                        if !prefix {
                            self.emit(Op::Dup);
                            self.emit(Op::Rot4);
                        }
                        self.emit(Op::Const(one));
                        self.emit(Op::Bin(bin));
                        self.emit(Op::SetIndex);
                        if !prefix {
                            self.emit(Op::Pop);
                        }
                    }
                    _ => unreachable!("parser validates update targets"),
                }
            }
            Expr::Binary(op, a, b) => {
                self.expr(a)?;
                self.expr(b)?;
                self.emit(Op::Bin(bin_of(op)));
            }
            Expr::Logical(op, a, b) => {
                self.expr(a)?;
                let j = self.emit(match *op {
                    "&&" => Op::JumpIfFalseKeep(0),
                    "||" => Op::JumpIfTrueKeep(0),
                    _ => Op::JumpIfNotNullishKeep(0),
                });
                self.expr(b)?;
                let h = self.here();
                self.patch(j, h);
            }
            Expr::Assign(op, t, v) => self.assign(op, t, v)?,
            Expr::Cond(c, a, b) => {
                self.expr(c)?;
                let j = self.emit(Op::JumpIfFalse(0));
                self.expr(a)?;
                let j2 = self.emit(Op::Jump(0));
                let h = self.here();
                self.patch(j, h);
                self.expr(b)?;
                let h = self.here();
                self.patch(j2, h);
            }
            Expr::Call(f, args) => {
                let desc = self.konst(&describe(f));
                match &**f {
                    Expr::Member(o, p) => {
                        self.expr(o)?;
                        self.emit(Op::Dup);
                        let k = self.konst(p);
                        self.emit(Op::GetProp(k));
                        self.emit(Op::Swap);
                    }
                    Expr::Index(o, i) => {
                        self.expr(o)?;
                        self.emit(Op::Dup);
                        self.expr(i)?;
                        self.emit(Op::GetIndex);
                        self.emit(Op::Swap);
                    }
                    f => {
                        self.expr(f)?;
                        self.emit(Op::Undef);
                    }
                }
                for a in args {
                    self.expr(a)?;
                }
                self.emit(Op::Call(args.len() as u16, desc));
            }
            Expr::New(f, args) => {
                let desc = self.konst(&describe(f));
                self.expr(f)?;
                for a in args {
                    self.expr(a)?;
                }
                self.emit(Op::New(args.len() as u16, desc));
            }
            Expr::Member(o, p) => {
                self.expr(o)?;
                let k = self.konst(p);
                self.emit(Op::GetProp(k));
            }
            Expr::Index(o, i) => {
                self.expr(o)?;
                self.expr(i)?;
                self.emit(Op::GetIndex);
            }
            Expr::Seq(xs) => {
                for (i, x) in xs.iter().enumerate() {
                    self.expr(x)?;
                    if i + 1 < xs.len() {
                        self.emit(Op::Pop);
                    }
                }
            }
        }
        Ok(())
    }

    fn assign(&mut self, op: &str, t: &Expr, v: &Expr) -> CResult<()> {
        let logical = matches!(op, "&&=" | "||=" | "??=");
        let bin = if op == "=" || logical {
            None
        } else {
            Some(bin_of(&op[..op.len() - 1]))
        };
        let short = |c: &mut Compiler| -> usize {
            c.emit(match op {
                "&&=" => Op::JumpIfFalseKeep(0),
                "||=" => Op::JumpIfTrueKeep(0),
                _ => Op::JumpIfNotNullishKeep(0),
            })
        };
        match t {
            Expr::Ident(n) => {
                if op == "=" {
                    self.expr(v)?;
                    self.set_var(n)?;
                } else if logical {
                    self.get_var(n)?;
                    // The *Keep jumps pop the tested value when they fall through.
                    let j = short(self);
                    self.expr(v)?;
                    self.set_var(n)?;
                    let h = self.here();
                    self.patch(j, h);
                } else {
                    self.get_var(n)?;
                    self.expr(v)?;
                    self.emit(Op::Bin(bin.unwrap()));
                    self.set_var(n)?;
                }
            }
            Expr::Member(o, p) => {
                self.expr(o)?;
                let k = self.konst(p);
                if op == "=" {
                    self.expr(v)?;
                } else if logical {
                    // obj -> obj obj.p ; if short: drop obj, keep value
                    self.emit(Op::Dup);
                    self.emit(Op::GetProp(k));
                    let j = short(self);
                    self.expr(v)?;
                    self.emit(Op::SetProp(k));
                    let skip = self.emit(Op::Jump(0));
                    let h = self.here();
                    self.patch(j, h);
                    self.emit(Op::Swap);
                    self.emit(Op::Pop);
                    let h = self.here();
                    self.patch(skip, h);
                    return Ok(());
                } else {
                    self.emit(Op::Dup);
                    self.emit(Op::GetProp(k));
                    self.expr(v)?;
                    self.emit(Op::Bin(bin.unwrap()));
                }
                self.emit(Op::SetProp(k));
            }
            Expr::Index(o, i) => {
                self.expr(o)?;
                self.expr(i)?;
                self.emit(Op::ToKey);
                if op == "=" {
                    self.expr(v)?;
                } else if logical {
                    return Err(CompileError::Unsupported(
                        "logical assignment to computed member",
                    ));
                } else {
                    self.emit(Op::Dup2);
                    self.emit(Op::GetIndex);
                    self.expr(v)?;
                    self.emit(Op::Bin(bin.unwrap()));
                }
                self.emit(Op::SetIndex);
            }
            _ => unreachable!("parser validates assignment targets"),
        }
        Ok(())
    }
}

fn bin_of(op: &str) -> Bin {
    match op {
        "+" => Bin::Add,
        "-" => Bin::Sub,
        "*" => Bin::Mul,
        "/" => Bin::Div,
        "%" => Bin::Mod,
        "**" => Bin::Exp,
        "&" => Bin::BitAnd,
        "|" => Bin::BitOr,
        "^" => Bin::BitXor,
        "<<" => Bin::Shl,
        ">>" => Bin::Shr,
        ">>>" => Bin::UShr,
        "==" => Bin::Eq,
        "!=" => Bin::Ne,
        "===" => Bin::StrictEq,
        "!==" => Bin::StrictNe,
        "<" => Bin::Lt,
        ">" => Bin::Gt,
        "<=" => Bin::Le,
        ">=" => Bin::Ge,
        "instanceof" => Bin::InstanceOf,
        _ => Bin::In,
    }
}
