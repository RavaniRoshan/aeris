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
    /// Copy the stack slot `n` below the top onto the top (Pick(0) == Dup).
    Pick(u8),
    /// [v] -> [iterator record] (GetIterator sync).
    GetIter,
    /// [rec] -> [value]: IteratorStepValue, Undefined once done.
    IterNextValue,
    /// [rec] -> [array of the remaining values].
    IterRest,
    /// [rec] -> []: IteratorClose if not done (normal completion).
    IterClose,
    /// [rec exc] -> throw exc after closing rec (if not done) and ignoring close errors.
    IterCloseThrow,
    /// [rec] -> [rec]: step, storing the value in the record; jump when done.
    ForOfStep(u32),
    /// [rec] -> [rec value]: the value stored by the last ForOfStep.
    IterCurrent,
    /// [v] -> [iterator record] (GetIterator async, with CreateAsyncFromSyncIterator).
    GetAsyncIter,
    /// [rec] -> [rec result]: Call(next) (the caller awaits the result).
    AsyncIterNext,
    /// [rec result] -> [rec]: validate the awaited result, store its value; jump when done.
    AsyncIterStep(u32),
    /// [rec] -> [innerResult] calling `return`, or [] and jump when there is no `return`.
    AsyncIterCloseCall(u32),
    /// [innerResult] -> []: TypeError unless the awaited `return` result is an object.
    AsyncIterCloseCheck,
    /// [rec exc] -> [exc innerResult], or [exc] and jump (no `return`, or it threw).
    AsyncCloseOnThrow(u32),
    /// Async yield*: [rec received mode] -> [rec mode innerResult]; jumps: no `throw` method
    /// ([rec]), no `return` method ([received]).
    AsyncYieldStarCall(u32, u32),
    /// Async yield*: [rec mode innerResult] -> [rec value] to yield, or [value] and jump to the
    /// first target (done after next/throw) or the second (done after return).
    AsyncYieldStarCheck(u32, u32),
    /// After an internal Await: [v mode] -> [v], or throw v (mode 1).
    AwaitResume,
    /// Throw a TypeError with the given string constant as message.
    ThrowTypeError(u32),
    /// Jump when the value `depth` slots below the top is null or undefined (keeps the stack).
    JumpIfNullish(u32, u8),
    /// [] -> [template object] for `Code::templates[i]` (GetTemplateObject, cached per site).
    TemplateObject(u32),
    /// [v] -> [for-in state]
    ForInPrep,
    /// [state] -> [state key], or jump when exhausted.
    ForInStep(u32),
    /// Throws TypeError when the top value is null/undefined (keeps it).
    RequireObjCoercible,
    /// [src] -> [holder] collecting keys used by an object pattern with a rest element.
    PatHolder,
    /// [holder key] -> [value]
    PatGet,
    /// [holder] -> [rest object]
    ObjRest,
    /// [arr v] -> [arr]
    ArrayPush,
    /// [arr iterable] -> [arr]
    ArraySpread,
    /// [arr] -> [arr] with length + 1
    ArrayHole,
    /// [obj src] -> [obj] (CopyDataProperties)
    CopyDataProps,
    /// [f this args-array] -> [result]
    CallArray(u32),
    /// [f args-array] -> [result]
    NewArray(u32),
    /// [v obj] -> [v]: obj.k = v
    SetPropRev(u32),
    /// [v obj key] -> [v]: obj[key] = v
    SetIndexRev,
    /// Generator start: suspend the frame and return the generator object to the caller.
    InitialYield,
    /// [v] -> suspend, producing v (raw: v is already an iterator result, for yield*).
    Yield(bool),
    /// [v] -> suspend the async function until the promise for v settles.
    Await,
    /// [v mode] -> [v]: mode 0 next (fall through), 1 throw v, 2 jump to the return path.
    ResumeDispatch(u32),
    /// yield* step (14.4.14): [rec v mode] -> [rec innerResult] to yield, or jump to
    /// (done target with [value]) / (return target with [value]).
    YieldStarStep(u32, u32),
    /// Move the value `n` below the top to the top.
    Roll(u8),
    /// [heritage-or-Empty ctorFn] -> [ctor proto] (ClassDefinitionEvaluation steps 8-16).
    MakeClass,
    /// [target key fn] -> [target]: MakeMethod + DefineMethodProperty / accessor.
    /// kind 0 method, 1 getter, 2 setter; enumerable for object literals.
    DefineMethod(u8, bool),
    /// [home fn] -> [fn]
    SetHome,
    /// [ctor proto initfn] -> [ctor proto]: initfn becomes ctor's [[Fields]] initializer.
    AttachFields,
    /// [ctor initfn] -> [ctor]: run a static initializer with this = ctor, home = ctor.
    RunStaticInit,
    /// Push a new Private Name (description const).
    NewPrivateName(u32),
    /// [obj sym] -> [v]
    GetPrivate,
    /// [obj sym v] -> [v]
    SetPrivate,
    /// [sym obj] -> [bool]
    PrivateIn,
    /// [obj sym v] -> []
    PrivateDefineField,
    /// [obj sym fn] -> []
    PrivateAddMethod,
    /// [obj sym getter setter] -> []
    PrivateAddAccessor,
    /// [obj key v] -> []: CreateDataPropertyOrThrow (public class fields).
    DefineFieldIndexed,
    /// Push HomeObject.[[GetPrototypeOf]]() of the running method.
    SuperBase,
    /// [this key base] -> [v]
    SuperGet,
    /// [this key base v] -> [v]
    SuperSet,
    /// [fn] -> [fn.[[GetPrototypeOf]]()]
    GetSuperCtor,
    /// [parent args-array newTarget] -> [result]
    SuperCall,
    /// [fn obj] -> [obj]: InitializeInstanceElements(obj, fn)
    InitFields,
    /// Base class constructor prologue: InitializeInstanceElements(this, callee).
    InitFieldsSelf,
    /// Push new.target of the running function (arrows: captured).
    NewTarget,
    /// Like InitEnv but throws ReferenceError if already initialized (`this` binding).
    InitThis(u16, u16),
    /// [v] -> [v]: TypeError unless v is an object (derived constructor return).
    CheckObject,
    /// Throw a ReferenceError with the given message const.
    ThrowRef(u32),
    /// [key fn] -> [fn]: SetFunctionName(fn, key) for anonymous functions with computed keys.
    SetFunctionNameFromKey,
    /// [obj v] -> [obj]: `__proto__: v` in an object literal (B.3.1 / 13.2.5.5).
    SetProtoLiteral,
    /// Regular expression literal (pattern const, flags const).
    RegExp(u32, u32),
    /// GlobalDeclarationInstantiation with the table `global_decls[i]` (checks, then creates).
    GlobalDeclare(u32),
    /// Initialize a top-level lexical binding in the realm's global lexical environment.
    InitGlobalLex(u32),
    /// CreateGlobalFunctionBinding: [fn] -> []
    DefineGlobalFunction(u32, bool),
    /// Call that is a direct eval when the callee is %eval% (argc, desc, eval_scopes index).
    CallEval(u16, u32, u32),
    /// Name lookups through eval-created bindings, then the global environment.
    DynGet(u32),
    DynSet(u32),
    DynTypeof(u32),
    /// Sloppy direct eval in a function: create a var binding in the function environment
    /// `depth` levels up (if absent).
    DeclareDynVar(u32, u16),
    /// ToNumeric operand +1 (true) or -1 (false), for Number or BigInt (update expressions).
    Inc(bool),
    /// BigInt literal from `Code::bigs`.
    BigConst(u32),
}

#[derive(Debug)]
pub struct Code {
    pub ops: Vec<Op>,
    /// String constants, shared (Rc) so loading one is a reference-count bump.
    pub consts: Vec<Rc<[u16]>>,
    pub nums: Vec<f64>,
    pub bigs: Vec<Rc<crate::bigint::BigInt>>,
    pub templates: Vec<Rc<crate::ast::TemplateSite>>,

    pub functions: Vec<Rc<FuncCode>>,
    pub lines: Vec<u32>,
    /// Binding name (const index) for env access instructions, for TDZ error messages.
    pub env_names: HashMap<usize, u32>,
    /// GlobalDeclarationInstantiation tables (scripts) referenced by Op::GlobalDeclare.
    pub global_decls: Vec<GlobalDecls>,
    /// Static scope chains captured at direct eval call sites (Op::CallEval).
    pub eval_scopes: Vec<Rc<EvalCapture>>,
}

/// The compile-time scope chain at a direct eval call site, so eval code compiled at run
/// time resolves names to the same (depth, slot) environment locations.
#[derive(Debug, Clone)]
pub struct EvalCapture {
    pub fns: Vec<CapturedFn>,
    pub strict: bool,
    pub new_target_ok: bool,
    pub in_method: bool,
    pub allow_super_call: bool,
    pub in_field_init: bool,
    pub private_names: Vec<String>,
}

/// One captured scope: (name, slot, kind code) bindings and whether it has an environment.
pub type CapturedScope = (Vec<(String, u16, u8)>, bool);

#[derive(Debug, Clone)]
pub struct CapturedFn {
    pub arrow: bool,
    pub is_script: bool,
    pub dynamic: bool,
    /// (names -> (slot, kind code 0 var / 1 let / 2 const), has environment)
    pub scopes: Vec<CapturedScope>,
}

/// Names a script (or global eval) declares at the top level (16.1.7 / 19.2.1.3).
#[derive(Debug, Default)]
pub struct GlobalDecls {
    /// (name, is_const)
    pub lex: Vec<(Rc<[u16]>, bool)>,
    pub vars: Vec<Rc<[u16]>>,
    pub funcs: Vec<Rc<[u16]>>,
    /// Bindings created by eval code are deletable (configurable).
    pub deletable: bool,
}

#[derive(Debug)]
pub struct FuncCode {
    pub name: String,
    pub nparams: usize,
    pub nslots: usize,
    pub arrow: bool,
    pub strict: bool,
    /// Value of the function's `length` property (ExpectedArgumentCount).
    pub length: usize,
    /// Slot receiving an Array of the arguments after the positional parameters.
    pub rest_slot: Option<u16>,
    /// Slot receiving the arguments object, and the parameter slot mapped to each index
    /// (mapped arguments: sloppy functions with simple parameter lists).
    pub arguments_slot: Option<u16>,
    pub arguments_map: Option<Vec<u16>>,
    pub generator: bool,
    pub is_async: bool,
    /// Has [[Construct]] (ordinary non-arrow, non-method, non-generator functions).
    pub constructable: bool,
    /// Class constructor: [[Call]] throws; derived: `this` starts uninitialized.
    pub class_ctor: bool,
    pub derived: bool,
    /// Slot holding the function itself (named function expressions), if any.
    pub self_slot: Option<usize>,
    /// Slots that start uninitialized (let/const): reading them before initialization throws.
    pub tdz_slots: Vec<u16>,
    pub code: Code,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CompileError {
    Unsupported(&'static str),
    /// Early errors only detectable when compiling eval code against its context.
    SyntaxError(String),
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Var,
    Let,
    Const,
    /// Module import binding: reads property `.0` (const index) of the namespace object in
    /// the slot, or the namespace object itself (u32::MAX). Immutable.
    Import(u32),
}

struct Scope {
    names: HashMap<String, (u16, Kind)>,
    env: bool,
}

enum Unwind {
    Env,
    Try(Option<Vec<Stmt>>),
    /// A for-of iterator record on the operand stack: close it when leaving early.
    IterClose,
    /// A for-in state value on the operand stack: drop it when leaving early.
    PopValue,
    /// A for-await iterator record: AsyncIteratorClose (awaiting `return`) when leaving early.
    AsyncIterClose,
}

#[derive(Clone, Copy, PartialEq)]
enum CtxKind {
    Loop,
    Switch,
    /// Labelled non-iteration statement: only `break label` targets it.
    Block,
}

struct LoopCtx {
    breaks: Vec<usize>,
    continues: Vec<usize>,
    unwind_height: usize,
    kind: CtxKind,
    labels: Vec<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum BindMode {
    /// Destructuring assignment / for-of with an expression target.
    Assign,
    /// `var` declarations (PutValue on the resolved binding).
    Var,
    /// let/const/parameters/catch: InitializeReferencedBinding.
    Init,
}

struct Fn {
    code: Code,
    scopes: Vec<Scope>,
    unwind: Vec<Unwind>,
    loops: Vec<LoopCtx>,
    arrow: bool,
    is_script: bool,
    /// Labels waiting for the next loop/switch statement.
    pending_labels: Vec<String>,
    /// Slot of the implicit `arguments` binding, once referenced.
    arguments_slot: Option<u16>,
    /// Unresolved names are looked up through eval-created bindings (direct eval present).
    dynamic: bool,
    /// Eval code: expression statements update the completion value binding.
    completion: bool,
    /// Reconstructed from an eval capture: its environments already exist (no new slots).
    frozen: bool,
    /// Async generator body: `yield` awaits its operand, `return` awaits its value.
    async_gen: bool,
    /// Short-circuit jumps of the enclosing optional chains: (jump index, values to pop).
    opt_pads: Vec<Vec<(usize, u8)>>,
}

/// Per-class compile state (private methods needing installation).
struct ClassCtx {
    instance_private_methods: Vec<(String, u8)>,
}

pub struct Compiler {
    fns: Vec<Fn>,
    /// Top-level lexical names of the script being compiled (global lexical environment).
    script_lex: std::collections::HashSet<String>,
    classes: Vec<ClassCtx>,
    /// Set while compiling a class constructor: Some(derived).
    next_ctor: Option<bool>,
    /// Module code: import local name -> (namespace parameter, imported name or None for
    /// a namespace import).
    module_imports: HashMap<String, (String, Option<String>)>,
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
            Stmt::Var(VarKind::Var, ds) => {
                for (p, _) in ds {
                    p.names(out);
                }
            }
            Stmt::ForIn { left, body, .. } => {
                if let ForLeft::Decl(VarKind::Var, p) = left {
                    p.names(out);
                }
                collect_vars(std::slice::from_ref(body), out);
            }
            Stmt::Labeled(_, b) => collect_vars(std::slice::from_ref(b), out),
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
            Stmt::Var(k @ (VarKind::Let | VarKind::Const), ds) => {
                let kind = if *k == VarKind::Let {
                    Kind::Let
                } else {
                    Kind::Const
                };
                for (p, _) in ds {
                    out.extend(p.bound_names().into_iter().map(|n| (n, kind)));
                }
            }
            Stmt::Function(f) if fn_as_lexical => out.push((f.name.clone().unwrap(), Kind::Let)),
            Stmt::Class(c) => out.push((c.name.clone().unwrap(), Kind::Let)),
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
                bigs: vec![],
                templates: vec![],

                functions: vec![],
                lines: vec![],
                env_names: HashMap::new(),
                global_decls: vec![],
                eval_scopes: vec![],
            },
            scopes: vec![],
            unwind: vec![],
            loops: vec![],
            arrow,
            is_script,
            pending_labels: vec![],
            arguments_slot: None,
            dynamic: false,
            completion: false,
            frozen: false,
            async_gen: false,
            opt_pads: vec![],
        }
    }
}

pub fn compile_script(p: &Program) -> CResult<Rc<FuncCode>> {
    let mut c = Compiler {
        fns: vec![Fn::new(false, true)],
        script_lex: Default::default(),
        classes: vec![],
        next_ctor: None,
        module_imports: HashMap::new(),
    };
    // Top-level let/const/class live in the realm's global lexical environment (shared by
    // all scripts); var and function declarations are global object properties.
    let lex = lexical_decls(&p.body, false);
    let n = 0u16;
    c.f().scopes.push(Scope {
        names: HashMap::new(),
        env: true,
    });
    let mut vars = vec![];
    collect_vars(&p.body, &mut vars);
    let funcs: Vec<String> = p
        .body
        .iter()
        .filter_map(|s| match s {
            Stmt::Function(f) => f.name.clone(),
            _ => None,
        })
        .collect();
    let decls = GlobalDecls {
        lex: lex
            .iter()
            .map(|(n, k)| (s16(n).into(), *k == Kind::Const))
            .collect(),
        vars: vars
            .iter()
            .filter(|v| !funcs.contains(v))
            .map(|v| s16(v).into())
            .collect(),
        funcs: funcs.iter().map(|f| s16(f).into()).collect(),
        deletable: false,
    };
    c.script_lex = lex.iter().map(|(n, _)| n.clone()).collect();
    c.f().code.global_decls.push(decls);
    c.emit(Op::GlobalDeclare(0));
    for s in &p.body {
        if let Stmt::Function(f) = s {
            let idx = c.function(f)?;
            let k = c.konst(f.name.as_deref().unwrap());
            c.emit(Op::Closure(idx));
            c.emit(Op::DefineGlobalFunction(k, false));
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
        length: 0,
        rest_slot: None,
        arguments_slot: None,
        arguments_map: None,
        generator: false,
        is_async: false,
        constructable: false,
        class_ctor: false,
        derived: false,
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
            Op::ForOfStep(_) => Op::ForOfStep(target),
            Op::AsyncIterStep(_) => Op::AsyncIterStep(target),
            Op::JumpIfNullish(_, d) => Op::JumpIfNullish(target, d),
            Op::AsyncIterCloseCall(_) => Op::AsyncIterCloseCall(target),
            Op::AsyncCloseOnThrow(_) => Op::AsyncCloseOnThrow(target),
            Op::ForInStep(_) => Op::ForInStep(target),
            Op::ResumeDispatch(_) => Op::ResumeDispatch(target),
            o => panic!("patch target is not a jump: {o:?}"),
        };
    }
    fn konst(&mut self, s: &str) -> u32 {
        self.konst16(s16(s))
    }
    fn konst16(&mut self, s: JsStr) -> u32 {
        let consts = &mut self.f().code.consts;
        if let Some(i) = consts.iter().position(|c| **c == *s) {
            return i as u32;
        }
        consts.push(s.into());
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
    fn resolve(&mut self, name: &str) -> Option<(u16, u16, Kind)> {
        if let Some(r) = self.resolve_scopes(name) {
            return Some(r);
        }
        // Module import bindings: the namespace parameter of the requested module.
        let (param, import) = self.module_imports.get(name).cloned()?;
        let (d, s, _) = self.resolve_scopes(&param)?;
        let k = match import {
            Some(n) => self.konst(&n),
            None => u32::MAX,
        };
        Some((d, s, Kind::Import(k)))
    }

    fn resolve_scopes(&self, name: &str) -> Option<(u16, u16, Kind)> {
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

    /// `arguments` not otherwise bound: materialize the arguments object binding in the
    /// nearest non-arrow function (FunctionDeclarationInstantiation step 22).
    fn arguments_check(&mut self, name: &str) -> CResult<()> {
        if name != "arguments" {
            return Ok(());
        }
        // Only bindings up to the nearest non-arrow function count: an enclosing function's
        // arguments object must not satisfy a nested function's `arguments` reference.
        for f in self.fns.iter_mut().rev() {
            if f.scopes.iter().any(|s| s.names.contains_key("arguments")) {
                return Ok(());
            }
            if !f.arrow || f.is_script {
                if f.is_script || f.frozen {
                    return Ok(());
                }
                let scope = &mut f.scopes[0];
                let slot = scope.names.len() as u16;
                scope.names.insert("arguments".into(), (slot, Kind::Var));
                f.arguments_slot = Some(slot);
                return Ok(());
            }
        }
        Ok(())
    }

    fn get_var(&mut self, name: &str) -> CResult<()> {
        self.arguments_check(name)?;
        match self.resolve(name) {
            Some((d, s, Kind::Import(imp))) => {
                let k = self.konst(name);
                let at = self.emit(Op::GetEnv(d, s));
                self.f().code.env_names.insert(at, k);
                if imp != u32::MAX {
                    self.emit(Op::GetProp(imp));
                }
                at
            }
            Some((d, s, _)) => {
                let k = self.konst(name);
                let at = self.emit(Op::GetEnv(d, s));
                self.f().code.env_names.insert(at, k);
                at
            }
            None => {
                let k = self.konst(name);
                if self.dynamic_names() {
                    self.emit(Op::DynGet(k))
                } else {
                    self.emit(Op::GetGlobal(k))
                }
            }
        };
        Ok(())
    }

    /// Inside a function (or eval code) whose scope may gain bindings at run time.
    fn dynamic_names(&self) -> bool {
        self.fns.iter().any(|f| f.dynamic)
    }
    /// Value to assign is on the stack; leaves it.
    fn set_var(&mut self, name: &str) -> CResult<()> {
        self.arguments_check(name)?;
        match self.resolve(name) {
            Some((_, _, Kind::Const | Kind::Import(_))) => {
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
                if self.dynamic_names() {
                    self.emit(Op::DynSet(k))
                } else {
                    self.emit(Op::SetGlobal(k))
                }
            }
        };
        Ok(())
    }
    fn init_var(&mut self, name: &str) -> CResult<()> {
        match self.resolve(name) {
            Some((d, s, _)) => {
                self.emit(Op::InitEnv(d, s));
            }
            None if self.fns.len() == 1 && self.script_lex.contains(name) => {
                let k = self.konst(name);
                self.emit(Op::InitGlobalLex(k));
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
        let class_ctor = self.next_ctor.take();
        let mut fnc = Fn::new(f.arrow, false);
        fnc.async_gen = f.is_async && f.generator;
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
        // Positional parameter slots come first (pattern parameters get a hidden slot).
        for (i, (p, _)) in f.params.iter().enumerate() {
            match p {
                Pattern::Ident(n) => add(n, Kind::Var, &mut names, &mut order),
                _ => add(&format!("%param{i}"), Kind::Var, &mut names, &mut order),
            }
        }
        // Duplicate simple parameter names (sloppy mode) share one slot; keep positions aligned.
        let positional = f.params.len();
        while order.len() < positional {
            let i = order.len();
            add(&format!("%dup{i}"), Kind::Var, &mut names, &mut order);
        }
        let nparams = order.len();
        let rest_slot = f.rest.as_ref().map(|r| {
            match r {
                Pattern::Ident(n) => add(n, Kind::Var, &mut names, &mut order),
                _ => add("%rest", Kind::Var, &mut names, &mut order),
            }
            names[match r {
                Pattern::Ident(n) => n.as_str(),
                _ => "%rest",
            }]
            .0
        });
        for (p, _) in &f.params {
            if !matches!(p, Pattern::Ident(_)) {
                for n in p.bound_names() {
                    add(&n, Kind::Var, &mut names, &mut order);
                }
            }
        }
        if let Some(r) = &f.rest {
            if !matches!(r, Pattern::Ident(_)) {
                for n in r.bound_names() {
                    add(&n, Kind::Var, &mut names, &mut order);
                }
            }
        }
        let length = f
            .params
            .iter()
            .position(|(_, d)| d.is_some())
            .unwrap_or(f.params.len());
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
        if class_ctor == Some(true) {
            // Derived constructors: `this`, new.target and the active function live in
            // bindings so arrows can observe super() binding `this` later.
            add("%this", Kind::Let, &mut names, &mut order);
            add("%nt", Kind::Var, &mut names, &mut order);
            add("%fn", Kind::Var, &mut names, &mut order);
        }
        let nslots = order.len();
        let mut tdz_slots: Vec<u16> = names
            .values()
            .filter(|(_, k)| *k != Kind::Var)
            .map(|(s, _)| *s)
            .collect();
        tdz_slots.sort();
        fnc.scopes.push(Scope { names, env: true });
        fnc.dynamic = contains_direct_eval(&f.body) || params_have_eval(f);
        let tainted = fnc.dynamic;
        self.fns.push(fnc);
        if tainted {
            // Eval code may reference `arguments`: materialize the binding up front.
            self.arguments_check("arguments")?;
        }
        match class_ctor {
            Some(false) => {
                self.emit(Op::InitFieldsSelf);
            }
            Some(true) => {
                self.emit(Op::NewTarget);
                self.init_var("%nt")?;
                self.emit(Op::Callee);
                self.init_var("%fn")?;
            }
            None => {}
        }
        if f.is_async && !f.generator {
            // AsyncFunctionStart before FunctionDeclarationInstantiation: parameter errors
            // reject the returned promise instead of throwing synchronously.
            self.emit(Op::InitialYield);
            self.emit_resume()?;
            self.emit(Op::Pop);
        }
        // Default parameter values and parameter patterns, left to right.
        for (i, (p, d)) in f.params.iter().enumerate() {
            let slot = match p {
                Pattern::Ident(n) => self.f().scopes[0].names[n.as_str()].0,
                _ => i as u16,
            };
            if d.is_none() && matches!(p, Pattern::Ident(_)) {
                continue;
            }
            self.emit(Op::GetEnv(0, slot));
            self.default_value(d, Some(p))?;
            match p {
                Pattern::Ident(_) => {
                    self.emit(Op::InitEnv(0, slot));
                }
                p => self.bind(p, BindMode::Init)?,
            }
        }
        if let (Some(r), Some(slot)) = (&f.rest, rest_slot) {
            if !matches!(r, Pattern::Ident(_)) {
                self.emit(Op::GetEnv(0, slot));
                self.bind(r, BindMode::Init)?;
            }
        }
        for s in &f.body {
            if let Stmt::Function(g) = s {
                let idx = self.function(g)?;
                self.emit(Op::Closure(idx));
                self.init_var(g.name.as_deref().unwrap())?;
            }
        }
        if f.generator {
            self.emit(Op::InitialYield);
            self.emit_resume()?;
            self.emit(Op::Pop);
        }
        self.stmts(&f.body)?;
        self.emit(Op::Undef);
        self.emit_return()?;
        let done = self.fns.pop().unwrap();
        let nslots = nslots.max(done.scopes[0].names.len());
        let simple = f.rest.is_none()
            && f.params
                .iter()
                .all(|(p, d)| matches!(p, Pattern::Ident(_)) && d.is_none());
        let arguments_map = (done.arguments_slot.is_some() && simple && !f.strict).then(|| {
            f.params
                .iter()
                .map(|(p, _)| match p {
                    Pattern::Ident(n) => done.scopes[0].names[n.as_str()].0,
                    _ => unreachable!(),
                })
                .collect()
        });
        let fc = FuncCode {
            name: match f.name.as_deref() {
                Some(crate::ast::DEFAULT_LOCAL) => "default".into(),
                n => n.unwrap_or_default().to_string(),
            },
            nparams,
            nslots,
            arguments_slot: done.arguments_slot,
            arguments_map,
            generator: f.generator,
            is_async: f.is_async,
            constructable: (!f.arrow && !f.method && !f.generator && !f.is_async)
                || class_ctor.is_some(),
            class_ctor: class_ctor.is_some(),
            derived: class_ctor == Some(true),
            arrow: f.arrow,
            strict: f.strict,
            length,
            rest_slot,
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

    /// Emit unwinding (PopEnv / LeaveTry + inline finally / iterator close) down to `height`.
    /// `carry`: a completion value sits on top of the operand stack and must be preserved.
    fn unwind_to(&mut self, height: usize, carry: bool) -> CResult<()> {
        let mut i = self.f().unwind.len();
        let mut envs_popped = 0;
        while i > height {
            i -= 1;
            match &self.f().unwind[i] {
                Unwind::Env => {
                    self.emit(Op::PopEnv);
                    envs_popped += 1;
                }
                Unwind::AsyncIterClose => {
                    if carry {
                        self.emit(Op::Swap);
                    }
                    self.emit_async_close()?;
                }
                Unwind::IterClose | Unwind::PopValue => {
                    let close = matches!(self.f().unwind[i], Unwind::IterClose);
                    if carry {
                        self.emit(Op::Swap);
                    }
                    self.emit(if close { Op::IterClose } else { Op::Pop });
                }
                Unwind::Try(fin) => {
                    let fin = fin.clone();
                    self.emit(Op::LeaveTry);
                    if let Some(fin) = fin {
                        // Compile the finally body with the unwind stack truncated below this try
                        // and the scopes whose environments were already popped removed, so
                        // name resolution depths match the runtime environment chain.
                        let saved: Vec<Unwind> = self.f().unwind.drain(i..).collect();
                        let mut removed = vec![];
                        let mut n = envs_popped;
                        while n > 0 {
                            let s = self.f().scopes.pop().expect("scope for popped env");
                            if s.env {
                                n -= 1;
                            }
                            removed.push(s);
                        }
                        let r = self.block_stmts(&fin);
                        while let Some(s) = removed.pop() {
                            self.f().scopes.push(s);
                        }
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
        match s {
            Stmt::Empty => {}
            Stmt::Expr(e) => {
                self.expr(e)?;
                if self.f().completion {
                    self.set_var("%completion")?;
                }
                self.emit(Op::Pop);
            }
            Stmt::If(..)
            | Stmt::While(..)
            | Stmt::DoWhile(..)
            | Stmt::For { .. }
            | Stmt::ForIn { .. }
            | Stmt::Switch(..)
            | Stmt::Try { .. }
                if self.f().completion =>
            {
                // These statements produce `undefined` unless an inner statement completes
                // with a value (UpdateEmpty(stmtResult, undefined)).
                self.emit(Op::Undef);
                self.set_var("%completion")?;
                self.emit(Op::Pop);
                let r = self.stmt_inner(s);
                r?;
            }
            s => self.stmt_inner(s)?,
        }
        Ok(())
    }

    fn stmt_inner(&mut self, s: &Stmt) -> CResult<()> {
        let at_fn_top = self.f().scopes.len() == 1;
        match s {
            Stmt::Empty => {}
            Stmt::Expr(e) => {
                self.expr(e)?;
                if self.f().completion {
                    self.set_var("%completion")?;
                }
                self.emit(Op::Pop);
            }
            Stmt::Var(kind, ds) => {
                for (p, init) in ds {
                    match (kind, init) {
                        (VarKind::Var, None) => {}
                        (VarKind::Var, Some(e)) => {
                            self.named_expr(e, p)?;
                            self.bind(p, BindMode::Var)?;
                        }
                        (_, init) => {
                            match init {
                                Some(e) => self.named_expr(e, p)?,
                                None => {
                                    self.emit(Op::Undef);
                                }
                            }
                            self.bind(p, BindMode::Init)?;
                        }
                    }
                }
            }
            Stmt::Class(c) => {
                self.class(c, None)?;
                self.init_var(c.name.as_deref().unwrap())?;
            }
            Stmt::Labeled(l, body) => {
                let is_target = matches!(
                    **body,
                    Stmt::While(..)
                        | Stmt::DoWhile(..)
                        | Stmt::For { .. }
                        | Stmt::ForIn { .. }
                        | Stmt::Switch(..)
                        | Stmt::Labeled(..)
                );
                self.f().pending_labels.push(l.clone());
                if is_target {
                    self.stmt(body)?;
                } else {
                    self.push_ctx(CtxKind::Block);
                    self.stmt(body)?;
                    let end = self.here();
                    self.finish_loop(end);
                }
            }
            Stmt::ForIn {
                left,
                right,
                body,
                of,
                is_await: false,
            } => self.for_in_of(left, right, body, *of)?,
            Stmt::ForIn {
                left,
                right,
                body,
                is_await: true,
                ..
            } => self.for_await_of(left, right, body)?,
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
                self.push_ctx(CtxKind::Loop);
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
                let labels = std::mem::take(&mut self.f().pending_labels);
                let decls = match init.as_deref() {
                    Some(s @ Stmt::Var(VarKind::Let | VarKind::Const, _)) => {
                        lexical_decls(std::slice::from_ref(s), false)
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
                self.f().pending_labels = labels;
                self.push_ctx(CtxKind::Loop);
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
            Stmt::Break(l) => {
                let (h, idx) = self.loop_target(false, l.as_deref());
                self.unwind_to(h, false)?;
                let j = self.emit(Op::Jump(0));
                self.f().loops[idx].breaks.push(j);
            }
            Stmt::Continue(l) => {
                let (h, idx) = self.loop_target(true, l.as_deref());
                self.unwind_to(h, false)?;
                let j = self.emit(Op::Jump(0));
                self.f().loops[idx].continues.push(j);
            }
            Stmt::Return(v) => {
                match v {
                    Some(v) => {
                        self.expr(v)?;
                        if self.f().async_gen {
                            self.emit(Op::Await);
                            self.emit(Op::AwaitResume);
                        }
                    }
                    None => {
                        self.emit(Op::Undef);
                    }
                }
                self.unwind_to(0, true)?;
                self.emit_return()?;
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
                let labels = std::mem::take(&mut self.f().pending_labels);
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
                self.f().pending_labels = labels;
                self.push_ctx(CtxKind::Switch);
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

    fn push_ctx(&mut self, kind: CtxKind) {
        let h = self.f().unwind.len();
        let labels = std::mem::take(&mut self.f().pending_labels);
        self.f().loops.push(LoopCtx {
            breaks: vec![],
            continues: vec![],
            unwind_height: h,
            kind,
            labels,
        });
    }

    fn loop_body(&mut self, b: &Stmt, cont: u32) -> CResult<()> {
        self.push_ctx(CtxKind::Loop);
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

    /// Returns (unwind height, ctx index) of the break/continue target.
    fn loop_target(&mut self, cont: bool, label: Option<&str>) -> (usize, usize) {
        let loops = &self.f().loops;
        for (i, l) in loops.iter().enumerate().rev() {
            let ok = match label {
                Some(lb) => l.labels.iter().any(|x| x == lb),
                None => match l.kind {
                    CtxKind::Loop => true,
                    CtxKind::Switch => !cont,
                    CtxKind::Block => false,
                },
            };
            if ok {
                return (l.unwind_height, i);
            }
        }
        unreachable!("parser rejects break/continue without a target")
    }

    /// for-in / for-of (14.7.5) with iterator close on abrupt exits.
    fn for_in_of(&mut self, left: &ForLeft, right: &Expr, body: &Stmt, of: bool) -> CResult<()> {
        let labels = std::mem::take(&mut self.f().pending_labels);
        let (decls, pat, mode) = match left {
            ForLeft::Decl(VarKind::Var, p) => (vec![], p, BindMode::Var),
            ForLeft::Decl(k, p) => {
                let kind = if *k == VarKind::Let {
                    Kind::Let
                } else {
                    Kind::Const
                };
                let d: Vec<(String, Kind)> =
                    p.bound_names().into_iter().map(|n| (n, kind)).collect();
                (d, p, BindMode::Init)
            }
            ForLeft::Pattern(p) => (vec![], p, BindMode::Assign),
        };
        // TDZ environment for the bound names while evaluating the right-hand side.
        if !decls.is_empty() {
            self.push_block_scope(decls.clone());
            self.expr(right)?;
            self.pop_block_scope();
        } else {
            self.expr(right)?;
        }
        self.emit(if of { Op::GetIter } else { Op::ForInPrep });
        // for-of: ForOfStep keeps the value in the record so the try below starts at [rec].
        self.f().unwind.push(if of {
            Unwind::IterClose
        } else {
            Unwind::PopValue
        });
        self.f().pending_labels = labels;
        self.push_ctx(CtxKind::Loop);
        let start = self.here();
        let step = self.emit(if of {
            Op::ForOfStep(0)
        } else {
            Op::ForInStep(0)
        });
        let enter = if of {
            let e = self.emit(Op::EnterTry(0));
            self.f().unwind.push(Unwind::Try(None));
            Some(e)
        } else {
            None
        };
        if of {
            self.emit(Op::IterCurrent);
        }
        let scoped = self.push_block_scope(decls);
        self.bind(pat, mode)?;
        self.stmt(body)?;
        let _ = scoped;
        self.pop_block_scope();
        if of {
            self.f().unwind.pop();
            self.emit(Op::LeaveTry);
        }
        let cont = self.here();
        for p in std::mem::take(&mut self.f().loops.last_mut().unwrap().continues) {
            self.patch(p, cont);
        }
        self.emit(Op::Jump(start));
        // break: close the iterator (for-of) / drop the state (for-in).
        let brk = self.here();
        self.emit(if of { Op::IterClose } else { Op::Pop });
        let to_end = self.emit(Op::Jump(0));
        let l = self.f().loops.pop().unwrap();
        for p in l.breaks {
            self.patch(p, brk);
        }
        if let Some(e) = enter {
            let h = self.here();
            self.patch(e, h);
            self.emit(Op::IterCloseThrow);
        }
        let exit = self.here();
        self.patch(step, exit);
        self.emit(Op::Pop);
        let end = self.here();
        self.patch(to_end, end);
        self.f().unwind.pop();
        Ok(())
    }

    /// for await (... of ...) (14.7.5.6-7 with iteratorKind async).
    fn for_await_of(&mut self, left: &ForLeft, right: &Expr, body: &Stmt) -> CResult<()> {
        let labels = std::mem::take(&mut self.f().pending_labels);
        let (decls, pat, mode) = match left {
            ForLeft::Decl(VarKind::Var, p) => (vec![], p, BindMode::Var),
            ForLeft::Decl(k, p) => {
                let kind = if *k == VarKind::Let {
                    Kind::Let
                } else {
                    Kind::Const
                };
                let d: Vec<(String, Kind)> =
                    p.bound_names().into_iter().map(|n| (n, kind)).collect();
                (d, p, BindMode::Init)
            }
            ForLeft::Pattern(p) => (vec![], p, BindMode::Assign),
        };
        if !decls.is_empty() {
            self.push_block_scope(decls.clone());
            self.expr(right)?;
            self.pop_block_scope();
        } else {
            self.expr(right)?;
        }
        self.emit(Op::GetAsyncIter);
        self.f().unwind.push(Unwind::AsyncIterClose);
        self.f().pending_labels = labels;
        self.push_ctx(CtxKind::Loop);
        let start = self.here();
        self.emit(Op::AsyncIterNext);
        self.emit(Op::Await);
        self.emit(Op::AwaitResume);
        let step = self.emit(Op::AsyncIterStep(0));
        let enter = self.emit(Op::EnterTry(0));
        self.f().unwind.push(Unwind::Try(None));
        self.emit(Op::IterCurrent);
        self.push_block_scope(decls);
        self.bind(pat, mode)?;
        self.stmt(body)?;
        self.pop_block_scope();
        self.f().unwind.pop();
        self.emit(Op::LeaveTry);
        let cont = self.here();
        for p in std::mem::take(&mut self.f().loops.last_mut().unwrap().continues) {
            self.patch(p, cont);
        }
        self.emit(Op::Jump(start));
        // break: AsyncIteratorClose with a normal completion.
        let brk = self.here();
        self.emit_async_close()?;
        let to_end = self.emit(Op::Jump(0));
        let l = self.f().loops.pop().unwrap();
        for p in l.breaks {
            self.patch(p, brk);
        }
        // Throw from the body: AsyncIteratorClose with a throw completion (the original
        // exception wins; `return` errors and rejections are ignored).
        let h = self.here();
        self.patch(enter, h);
        let no_close = self.emit(Op::AsyncCloseOnThrow(0));
        let inner = self.emit(Op::EnterTry(0));
        self.emit(Op::Await);
        self.emit(Op::AwaitResume);
        self.emit(Op::Pop);
        self.emit(Op::LeaveTry);
        let rethrow = self.here();
        self.patch(no_close, rethrow);
        self.emit(Op::Throw);
        let h2 = self.here();
        self.patch(inner, h2);
        self.emit(Op::Pop);
        self.emit(Op::Throw);
        let exit = self.here();
        self.patch(step, exit);
        self.emit(Op::Pop);
        let end = self.here();
        self.patch(to_end, end);
        self.f().unwind.pop();
        Ok(())
    }

    /// Evaluate an initializer, naming anonymous functions after a simple binding target.
    fn named_expr(&mut self, e: &Expr, target: &Pattern) -> CResult<()> {
        match (e, target) {
            (Expr::Class(c), Pattern::Ident(n)) if c.name.is_none() => {
                let n = if n == crate::ast::DEFAULT_LOCAL {
                    "default"
                } else {
                    n.as_str()
                };
                self.class(c, Some(n))
            }
            (Expr::Function(f), Pattern::Ident(n)) if f.name.is_none() => {
                let mut g = (**f).clone();
                g.name = Some(if n == crate::ast::DEFAULT_LOCAL {
                    "default".into()
                } else {
                    n.clone()
                });
                g.binds_self = false;
                let idx = self.function(&g)?;
                self.emit(Op::Closure(idx));
                Ok(())
            }
            _ => self.expr(e),
        }
    }

    /// [v] -> [v or default]: apply an initializer when v is undefined.
    fn default_value(&mut self, d: &Option<Expr>, target: Option<&Pattern>) -> CResult<()> {
        let Some(d) = d else { return Ok(()) };
        self.emit(Op::Dup);
        self.emit(Op::Undef);
        self.emit(Op::Bin(Bin::StrictEq));
        let j = self.emit(Op::JumpIfFalse(0));
        self.emit(Op::Pop);
        match target {
            Some(t) => self.named_expr(d, t)?,
            None => self.expr(d)?,
        }
        let h = self.here();
        self.patch(j, h);
        Ok(())
    }

    /// Push the reference parts of an assignment target; returns how many values were pushed.
    fn prepare_target(&mut self, p: &Pattern) -> CResult<u8> {
        match p {
            Pattern::Target(t)
                if matches!(
                    **t,
                    Expr::PrivateMember(..) | Expr::SuperMember(_) | Expr::SuperIndex(_)
                ) =>
            {
                self.ref_push(t)
            }
            Pattern::Target(t) => match &**t {
                Expr::Member(o, _) => {
                    self.expr(o)?;
                    Ok(1)
                }
                Expr::Index(o, k) => {
                    self.expr(o)?;
                    self.expr(k)?;
                    self.emit(Op::ToKey);
                    Ok(2)
                }
                _ => unreachable!("parser validates targets"),
            },
            _ => Ok(0),
        }
    }

    /// [prepared.., v] -> []: complete a binding started by prepare_target.
    fn finish_target(&mut self, p: &Pattern, mode: BindMode) -> CResult<()> {
        match p {
            Pattern::Target(t) => {
                match &**t {
                    Expr::Member(_, name) => {
                        let k = self.konst(name);
                        self.emit(Op::SetProp(k));
                    }
                    Expr::Index(..) => {
                        self.emit(Op::SetIndex);
                    }
                    t => self.ref_set(t)?,
                }
                self.emit(Op::Pop);
                Ok(())
            }
            p => self.bind(p, mode),
        }
    }

    /// [v] -> []: bind a value to a pattern (BindingInitialization / DestructuringAssignment).
    fn bind(&mut self, p: &Pattern, mode: BindMode) -> CResult<()> {
        match p {
            Pattern::Ident(n) => match mode {
                BindMode::Init => self.init_var(n)?,
                _ => {
                    self.set_var(n)?;
                    self.emit(Op::Pop);
                }
            },
            Pattern::Target(t)
                if matches!(
                    **t,
                    Expr::PrivateMember(..) | Expr::SuperMember(_) | Expr::SuperIndex(_)
                ) =>
            {
                // [v] -> [parts v]
                let n = self.ref_push(t)?;
                self.emit(Op::Roll(n));
                self.ref_set(t)?;
                self.emit(Op::Pop);
            }
            Pattern::Target(t) => {
                match &**t {
                    Expr::Member(o, name) => {
                        self.expr(o)?;
                        let k = self.konst(name);
                        self.emit(Op::SetPropRev(k));
                    }
                    Expr::Index(o, k) => {
                        self.expr(o)?;
                        self.expr(k)?;
                        self.emit(Op::ToKey);
                        self.emit(Op::SetIndexRev);
                    }
                    _ => unreachable!("parser validates targets"),
                }
                self.emit(Op::Pop);
            }
            Pattern::Array { elems, rest } => {
                self.emit(Op::GetIter);
                let enter = self.emit(Op::EnterTry(0));
                for e in elems {
                    match e {
                        None => {
                            self.emit(Op::Dup);
                            self.emit(Op::IterNextValue);
                            self.emit(Op::Pop);
                        }
                        Some((p, d)) => {
                            let n = self.prepare_target(p)?;
                            self.emit(Op::Pick(n));
                            self.emit(Op::IterNextValue);
                            self.default_value(d, Some(p))?;
                            self.finish_target(p, mode)?;
                        }
                    }
                }
                if let Some(r) = rest {
                    let n = self.prepare_target(r)?;
                    self.emit(Op::Pick(n));
                    self.emit(Op::IterRest);
                    self.finish_target(r, mode)?;
                }
                self.emit(Op::LeaveTry);
                self.emit(Op::IterClose);
                let j = self.emit(Op::Jump(0));
                let h = self.here();
                self.patch(enter, h);
                self.emit(Op::IterCloseThrow);
                let end = self.here();
                self.patch(j, end);
            }
            Pattern::Object { props, rest } => {
                self.emit(Op::RequireObjCoercible);
                let holder = rest.is_some();
                if holder {
                    self.emit(Op::PatHolder);
                }
                for (key, p, d) in props {
                    let computed = match key {
                        PropKey::Computed(k) => {
                            self.expr(k)?;
                            self.emit(Op::ToKey);
                            true
                        }
                        PropKey::Named(_) => false,
                    };
                    let n = self.prepare_target(p)?;
                    let below = n + computed as u8;
                    self.emit(Op::Pick(below));
                    match key {
                        PropKey::Named(k) => {
                            let k = self.konst16(k.clone());
                            if holder {
                                self.emit(Op::Const(k));
                                self.emit(Op::PatGet);
                            } else {
                                self.emit(Op::GetProp(k));
                            }
                        }
                        PropKey::Computed(_) => {
                            self.emit(Op::Pick(n + 1));
                            self.emit(if holder { Op::PatGet } else { Op::GetIndex });
                        }
                    }
                    self.default_value(d, Some(p))?;
                    self.finish_target(p, mode)?;
                    if computed {
                        self.emit(Op::Pop);
                    }
                }
                if let Some(r) = rest {
                    let n = self.prepare_target(r)?;
                    self.emit(Op::Pick(n));
                    self.emit(Op::ObjRest);
                    self.finish_target(r, mode)?;
                }
                self.emit(Op::Pop);
            }
        }
        Ok(())
    }

    /// Finally body run while the exception being rethrown sits on the operand stack: an
    /// abrupt exit from the finally (break/continue/return) must drop it.
    fn finally_with_pending_throw(&mut self, f: &[Stmt]) -> CResult<()> {
        self.f().unwind.push(Unwind::PopValue);
        let r = self.block_stmts(f);
        self.f().unwind.pop();
        r
    }

    fn try_stmt(
        &mut self,
        block: &[Stmt],
        param: &Option<Pattern>,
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
                        let names = p
                            .bound_names()
                            .into_iter()
                            .map(|n| (n, Kind::Let))
                            .collect();
                        self.push_block_scope(names);
                        self.bind(p, BindMode::Init)?;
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
                        self.finally_with_pending_throw(f)?;
                    }
                    self.emit(Op::Throw);
                }
            }
            None => {
                if let Some(f) = fin {
                    self.finally_with_pending_throw(f)?;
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
            Expr::Big(b) => {
                let bigs = &mut self.f().code.bigs;
                let k = match bigs.iter().position(|x| **x == *b) {
                    Some(i) => i,
                    None => {
                        bigs.push(Rc::new(b.clone()));
                        bigs.len() - 1
                    }
                };
                self.emit(Op::BigConst(k as u32));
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
            Expr::This => self.this_value()?,
            Expr::NewTarget => match self.resolve_fn_local("%nt") {
                Some((d, s)) => {
                    self.emit(Op::GetEnv(d, s));
                }
                None => {
                    self.emit(Op::NewTarget);
                }
            },
            Expr::Class(c) => self.class(c, None)?,
            Expr::RegExp(p, f) => {
                let p = self.konst16(p.clone());
                let f = self.konst16(f.clone());
                self.emit(Op::RegExp(p, f));
            }
            Expr::PrivateMember(o, n) => {
                self.expr(o)?;
                self.get_var(&format!("#{n}"))?;
                self.emit(Op::GetPrivate);
            }
            Expr::PrivateIn(n, o) => {
                self.get_var(&format!("#{n}"))?;
                self.expr(o)?;
                self.emit(Op::PrivateIn);
            }
            Expr::SuperMember(_) | Expr::SuperIndex(_) => {
                self.ref_push(e)?;
                self.emit(Op::SuperGet);
            }
            Expr::SuperCall(args) => self.super_call(args)?,
            Expr::FieldDefine(key, value) => {
                self.this_value()?;
                match key {
                    FieldKey::Named(k) => {
                        let k = self.konst16(k.clone());
                        self.emit(Op::Const(k));
                    }
                    FieldKey::Binding(b) => self.get_var(b)?,
                    FieldKey::Private(n) => self.get_var(&format!("#{n}"))?,
                }
                match value {
                    Some(v) => {
                        let fname = match key {
                            FieldKey::Named(k) => Some(String::from_utf16_lossy(k)),
                            FieldKey::Private(n) => Some(format!("#{n}")),
                            FieldKey::Binding(_) => None,
                        };
                        match (fname, &**v) {
                            (Some(n), v) => self.named_expr(v, &Pattern::Ident(n))?,
                            (None, Expr::Function(f)) if f.name.is_none() => {
                                // Computed key: name set at runtime from the key.
                                self.expr(v)?;
                                self.emit(Op::Pick(1));
                                self.emit(Op::Swap);
                                self.emit(Op::SetFunctionNameFromKey);
                            }
                            (None, v) => self.expr(v)?,
                        }
                    }
                    None => {
                        self.emit(Op::Undef);
                    }
                }
                self.emit(match key {
                    FieldKey::Private(_) => Op::PrivateDefineField,
                    _ => Op::DefineFieldIndexed,
                });
                self.emit(Op::Undef);
            }
            Expr::PrivateMethodsInstall => {
                let list = self
                    .classes
                    .last()
                    .map(|c| c.instance_private_methods.clone())
                    .unwrap_or_default();
                for (n, kind) in list {
                    self.private_method_add(&n, kind, None)?;
                }
                self.emit(Op::Undef);
            }
            Expr::Array(xs, _) if xs.iter().any(|x| matches!(x, Some(Expr::Spread(_)))) => {
                self.spread_list(xs.iter().map(|x| x.as_ref()))?;
            }
            Expr::Array(xs, _) => {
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
                    if p.kind == PropKind::Spread {
                        self.expr(&p.value)?;
                        self.emit(Op::CopyDataProps);
                        continue;
                    }
                    if p.method || p.kind != PropKind::Init {
                        // MethodDefinition: [[HomeObject]] = the literal (super property access).
                        match &p.key {
                            PropKey::Named(k) => {
                                let k = self.konst16(k.clone());
                                self.emit(Op::Const(k));
                            }
                            PropKey::Computed(k) => {
                                self.expr(k)?;
                                self.emit(Op::ToKey);
                            }
                        }
                        self.expr(&p.value)?;
                        let kind = match p.kind {
                            PropKind::Get => 1,
                            PropKind::Set => 2,
                            _ => 0,
                        };
                        self.emit(Op::DefineMethod(kind, true));
                        continue;
                    }
                    if let (PropKey::Named(k), PropKind::Init) = (&p.key, p.kind) {
                        let is_proto = *k == s16("__proto__");
                        let shorthand = matches!(&p.value, Expr::Ident(n) if n == "__proto__");
                        if is_proto && !shorthand {
                            self.expr(&p.value)?;
                            self.emit(Op::SetProtoLiteral);
                            continue;
                        }
                    }
                    match (&p.key, p.kind) {
                        (PropKey::Named(k), PropKind::Init) => {
                            match &p.value {
                                v @ (Expr::Function(_) | Expr::Class(_)) if anonymous_fn(v) => {
                                    let n = String::from_utf16_lossy(k);
                                    self.named_expr(v, &Pattern::Ident(n))?
                                }
                                v => self.expr(v)?,
                            }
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
                            match &p.value {
                                v @ (Expr::Function(_) | Expr::Class(_)) if anonymous_fn(v) => {
                                    self.expr(v)?;
                                    self.emit(Op::Pick(1));
                                    self.emit(Op::Swap);
                                    self.emit(Op::SetFunctionNameFromKey);
                                }
                                v => self.expr(v)?,
                            }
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
                            if self.resolve(n).is_none() {
                                let k = self.konst(n);
                                self.emit(if self.dynamic_names() {
                                    Op::DynTypeof(k)
                                } else {
                                    Op::TypeofGlobal(k)
                                });
                                return Ok(());
                            }
                        }
                    }
                    self.expr(a)?;
                    self.emit(Op::Typeof);
                }
                "delete" => match &**a {
                    Expr::SuperMember(_) | Expr::SuperIndex(_) => {
                        self.this_value()?;
                        self.emit(Op::Pop);
                        if let Expr::SuperIndex(k) = &**a {
                            self.expr(k)?;
                            self.emit(Op::Pop);
                        }
                        let m = self.konst("Unsupported reference to 'super'");
                        self.emit(Op::ThrowRef(m));
                    }
                    Expr::PrivateMember(..) => {
                        unreachable!("parser rejects delete of private names")
                    }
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
                    // delete a?.b: true when the chain short-circuits (13.5.1.2).
                    Expr::Optional(x) => {
                        self.f().opt_pads.push(vec![]);
                        match &**x {
                            Expr::Member(o, p) | Expr::OptMember(o, p) => {
                                self.expr(o)?;
                                if matches!(**x, Expr::OptMember(..)) {
                                    self.opt_check(0, 1);
                                }
                                let k = self.konst(p);
                                self.emit(Op::DeleteProp(k));
                            }
                            Expr::Index(o, k) | Expr::OptIndex(o, k) => {
                                self.expr(o)?;
                                if matches!(**x, Expr::OptIndex(..)) {
                                    self.opt_check(0, 1);
                                }
                                self.expr(k)?;
                                self.emit(Op::DeleteIndex);
                            }
                            x => {
                                self.expr(x)?;
                                self.emit(Op::Pop);
                                self.emit(Op::Bool(true));
                            }
                        }
                        self.finish_optional(&[Op::Bool(true)]);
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
                match &**target {
                    Expr::Ident(n) => {
                        self.get_var(n)?;
                        self.emit(Op::ToNumeric);
                        if !prefix {
                            self.emit(Op::Dup);
                        }
                        self.emit(Op::Inc(bin == Bin::Add));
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
                        self.emit(Op::Inc(bin == Bin::Add));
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
                        self.emit(Op::Inc(bin == Bin::Add));
                        self.emit(Op::SetIndex);
                        if !prefix {
                            self.emit(Op::Pop);
                        }
                    }
                    t => self.ref_update(op, *prefix, t)?,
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
            Expr::Call(f, args)
                if matches!(&**f, Expr::Ident(n) if n == "eval")
                    && !args.iter().any(|a| matches!(a, Expr::Spread(_))) =>
            {
                // Possibly a direct eval (13.3.6.1): decided at run time by the callee.
                let desc = self.konst("eval");
                self.get_var("eval")?;
                self.emit(Op::Undef);
                for a in args {
                    self.expr(a)?;
                }
                let cap = self.capture_scope();
                let funcs = &mut self.f().code.eval_scopes;
                funcs.push(Rc::new(cap));
                let idx = (funcs.len() - 1) as u32;
                self.emit(Op::CallEval(args.len() as u16, desc, idx));
            }
            Expr::Call(f, args) => {
                let desc = self.konst(&describe(f));
                self.callee_this(f)?;
                self.call_args(args, desc)?;
            }
            Expr::OptCall(f, args) => {
                let desc = self.konst(&describe(f));
                self.callee_this(f)?;
                self.opt_check(1, 2);
                self.call_args(args, desc)?;
            }
            Expr::TaggedTemplate(f, site, xs) => {
                let desc = self.konst(&describe(f));
                self.callee_this(f)?;
                let t = &mut self.f().code.templates;
                t.push(site.clone());
                let k = (t.len() - 1) as u32;
                self.emit(Op::TemplateObject(k));
                for x in xs {
                    self.expr(x)?;
                }
                self.emit(Op::Call(xs.len() as u16 + 1, desc));
            }
            Expr::Optional(x) => {
                self.f().opt_pads.push(vec![]);
                self.expr(x)?;
                self.finish_optional(&[Op::Undef]);
            }
            Expr::OptMember(o, p) => {
                self.expr(o)?;
                self.opt_check(0, 1);
                let k = self.konst(p);
                self.emit(Op::GetProp(k));
            }
            Expr::OptIndex(o, i) => {
                self.expr(o)?;
                self.opt_check(0, 1);
                self.expr(i)?;
                self.emit(Op::GetIndex);
            }
            Expr::OptPrivate(o, n) => {
                self.expr(o)?;
                self.opt_check(0, 1);
                self.get_var(&format!("#{n}"))?;
                self.emit(Op::GetPrivate);
            }
            Expr::New(f, args) => {
                let desc = self.konst(&describe(f));
                self.expr(f)?;
                if args.iter().any(|a| matches!(a, Expr::Spread(_))) {
                    self.spread_list(args.iter().map(Some))?;
                    self.emit(Op::NewArray(desc));
                } else {
                    for a in args {
                        self.expr(a)?;
                    }
                    self.emit(Op::New(args.len() as u16, desc));
                }
            }
            Expr::AssignPattern(p, v) => {
                self.expr(v)?;
                self.emit(Op::Dup);
                self.bind(p, BindMode::Assign)?;
            }
            Expr::Yield(arg, false) => {
                match arg {
                    Some(a) => self.expr(a)?,
                    None => {
                        self.emit(Op::Undef);
                    }
                }
                if self.f().async_gen {
                    self.emit(Op::Await);
                    self.emit(Op::AwaitResume);
                }
                self.emit(Op::Yield(false));
                self.emit_resume()?;
            }
            Expr::Yield(arg, true) if self.f().async_gen => {
                self.expr(arg.as_deref().expect("yield* has an operand"))?;
                self.emit(Op::GetAsyncIter);
                self.emit(Op::Undef);
                let zero = self.num(0.0);
                self.emit(Op::Const(zero));
                let l = self.here();
                let call = self.emit(Op::AsyncYieldStarCall(0, 0));
                self.emit(Op::Await);
                self.emit(Op::AwaitResume);
                let check = self.emit(Op::AsyncYieldStarCheck(0, 0));
                self.emit(Op::Yield(false));
                self.emit(Op::Jump(l));
                // No `throw` method: AsyncIteratorClose, then the protocol TypeError.
                let no_throw = self.here();
                let skip = self.emit(Op::AsyncIterCloseCall(0));
                self.emit(Op::Await);
                self.emit(Op::AwaitResume);
                self.emit(Op::AsyncIterCloseCheck);
                let s = self.here();
                self.patch(skip, s);
                let m = self.konst("The iterator does not provide a 'throw' method");
                self.emit(Op::ThrowTypeError(m));
                // No `return` method: await the received value, then return it.
                let ret_await = self.here();
                self.emit(Op::Await);
                self.emit(Op::AwaitResume);
                let ret = self.here();
                self.unwind_to(0, true)?;
                self.emit_return()?;
                let done = self.here();
                self.f().code.ops[call] = Op::AsyncYieldStarCall(no_throw, ret_await);
                self.f().code.ops[check] = Op::AsyncYieldStarCheck(done, ret);
            }
            Expr::Yield(arg, true) => {
                self.expr(arg.as_deref().expect("yield* has an operand"))?;
                self.emit(Op::GetIter);
                self.emit(Op::Undef);
                let zero = self.num(0.0);
                self.emit(Op::Const(zero));
                let l = self.here();
                let step = self.emit(Op::YieldStarStep(0, 0));
                self.emit(Op::Yield(true));
                self.emit(Op::Jump(l));
                let ret = self.here();
                self.unwind_to(0, true)?;
                self.emit_return()?;
                let done = self.here();
                self.f().code.ops[step] = Op::YieldStarStep(done, ret);
            }
            Expr::Await(a) => {
                self.expr(a)?;
                self.emit(Op::Await);
                self.emit_resume()?;
            }
            Expr::Spread(_) | Expr::CoverInit(..) => {
                unreachable!("parser only produces these inside literals/arguments")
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

    /// Snapshot of the static scope chain for a direct eval call site.
    fn capture_scope(&self) -> EvalCapture {
        let kind_code = |k: Kind| match k {
            Kind::Var => 0u8,
            Kind::Let => 1,
            Kind::Const | Kind::Import(_) => 2,
        };
        let fns = self
            .fns
            .iter()
            .map(|f| CapturedFn {
                arrow: f.arrow,
                is_script: f.is_script,
                dynamic: f.dynamic,
                scopes: f
                    .scopes
                    .iter()
                    .map(|s| {
                        (
                            s.names
                                .iter()
                                .map(|(n, (slot, k))| (n.clone(), *slot, kind_code(*k)))
                                .collect(),
                            s.env,
                        )
                    })
                    .collect(),
            })
            .collect();
        EvalCapture {
            fns,
            strict: false,
            new_target_ok: false,
            in_method: false,
            allow_super_call: false,
            in_field_init: false,
            private_names: vec![],
        }
    }

    /// `return` from the current function: derived constructors substitute/validate the value
    /// (10.2.2 [[Construct]] steps 10-12).
    fn emit_return(&mut self) -> CResult<()> {
        if !self.f().arrow && self.f().scopes[0].names.contains_key("%this") {
            self.emit(Op::Dup);
            self.emit(Op::Undef);
            self.emit(Op::Bin(Bin::StrictEq));
            let j = self.emit(Op::JumpIfFalse(0));
            self.emit(Op::Pop);
            // All block environments have been popped: `this` is in the function scope.
            let slot = self.f().scopes[0].names["%this"].0;
            let k = self.konst("this");
            let at = self.emit(Op::GetEnv(0, slot));
            self.f().code.env_names.insert(at, k);
            let j2 = self.emit(Op::Jump(0));
            let h = self.here();
            self.patch(j, h);
            self.emit(Op::CheckObject);
            let h = self.here();
            self.patch(j2, h);
        }
        self.emit(Op::Return);
        Ok(())
    }

    /// A function-scoped hidden binding visible through arrows but not through ordinary
    /// function boundaries (%this, %nt, %fn of derived constructors).
    fn resolve_fn_local(&self, name: &str) -> Option<(u16, u16)> {
        let mut depth = 0u16;
        for f in self.fns.iter().rev() {
            for s in f.scopes.iter().rev() {
                if let Some((slot, _)) = s.names.get(name) {
                    return Some((depth, *slot));
                }
                if s.env {
                    depth += 1;
                }
            }
            if !f.arrow {
                return None;
            }
        }
        None
    }

    fn this_value(&mut self) -> CResult<()> {
        match self.resolve_fn_local("%this") {
            Some((d, s)) => {
                let k = self.konst("this");
                let at = self.emit(Op::GetEnv(d, s));
                self.f().code.env_names.insert(at, k);
            }
            None => {
                self.emit(Op::This);
            }
        }
        Ok(())
    }

    /// Push the parts of a reference; returns their count.
    fn ref_push(&mut self, t: &Expr) -> CResult<u8> {
        Ok(match t {
            Expr::Ident(_) => 0,
            Expr::Member(o, _) => {
                self.expr(o)?;
                1
            }
            Expr::Index(o, k) => {
                self.expr(o)?;
                self.expr(k)?;
                self.emit(Op::ToKey);
                2
            }
            Expr::PrivateMember(o, n) => {
                self.expr(o)?;
                self.get_var(&format!("#{n}"))?;
                2
            }
            Expr::SuperMember(n) => {
                self.this_value()?;
                let k = self.konst(n);
                self.emit(Op::Const(k));
                self.emit(Op::SuperBase);
                3
            }
            Expr::SuperIndex(k) => {
                self.this_value()?;
                self.expr(k)?;
                self.emit(Op::ToKey);
                self.emit(Op::SuperBase);
                3
            }
            _ => unreachable!("parser validates reference targets"),
        })
    }

    /// [parts] -> [parts value]
    fn ref_get(&mut self, t: &Expr, n: u8) -> CResult<()> {
        match t {
            Expr::Ident(name) => self.get_var(name)?,
            Expr::Member(_, p) => {
                self.emit(Op::Dup);
                let k = self.konst(p);
                self.emit(Op::GetProp(k));
            }
            _ => {
                for _ in 0..n {
                    self.emit(Op::Pick(n - 1));
                }
                self.emit(match t {
                    Expr::Index(..) => Op::GetIndex,
                    Expr::PrivateMember(..) => Op::GetPrivate,
                    _ => Op::SuperGet,
                });
            }
        }
        Ok(())
    }

    /// [parts v] -> [v]
    fn ref_set(&mut self, t: &Expr) -> CResult<()> {
        match t {
            Expr::Ident(name) => self.set_var(name)?,
            Expr::Member(_, p) => {
                let k = self.konst(p);
                self.emit(Op::SetProp(k));
            }
            Expr::Index(..) => {
                self.emit(Op::SetIndex);
            }
            Expr::PrivateMember(..) => {
                self.emit(Op::SetPrivate);
            }
            _ => {
                self.emit(Op::SuperSet);
            }
        }
        Ok(())
    }

    /// Assignment / update through the generic reference helpers (private and super targets).
    fn ref_assign(&mut self, op: &str, t: &Expr, v: &Expr) -> CResult<()> {
        let n = self.ref_push(t)?;
        if op == "=" {
            self.expr(v)?;
            return self.ref_set(t);
        }
        self.ref_get(t, n)?;
        if matches!(op, "&&=" | "||=" | "??=") {
            let j = self.emit(match op {
                "&&=" => Op::JumpIfFalseKeep(0),
                "||=" => Op::JumpIfTrueKeep(0),
                _ => Op::JumpIfNotNullishKeep(0),
            });
            self.expr(v)?;
            self.ref_set(t)?;
            let skip = self.emit(Op::Jump(0));
            let h = self.here();
            self.patch(j, h);
            // Short-circuit: drop the reference parts below the kept value.
            for _ in 0..n {
                self.emit(Op::Swap);
                self.emit(Op::Pop);
            }
            let h = self.here();
            self.patch(skip, h);
            return Ok(());
        }
        self.expr(v)?;
        self.emit(Op::Bin(bin_of(&op[..op.len() - 1])));
        self.ref_set(t)
    }

    fn ref_update(&mut self, op: &str, prefix: bool, t: &Expr) -> CResult<()> {
        let bin = if op == "++" { Bin::Add } else { Bin::Sub };
        let n = self.ref_push(t)?;
        self.ref_get(t, n)?;
        self.emit(Op::ToNumeric);
        if !prefix {
            // [parts old] -> [old parts old] (rotate the group right by one)
            self.emit(Op::Dup);
            for _ in 0..=n {
                self.emit(Op::Roll(n + 1));
            }
        }
        self.emit(Op::Inc(bin == Bin::Add));
        self.ref_set(t)?;
        if !prefix {
            self.emit(Op::Pop);
        }
        Ok(())
    }

    /// `super(args)` (13.3.7.1).
    fn super_call(&mut self, args: &[Expr]) -> CResult<()> {
        let fnb = self
            .resolve_fn_local("%fn")
            .expect("parser allows super() only in derived constructors");
        self.emit(Op::GetEnv(fnb.0, fnb.1));
        self.emit(Op::GetSuperCtor);
        match args {
            [Expr::Spread(a)] if matches!(&**a, Expr::Ident(n) if n == "%restargs") => {
                // Default derived constructor: forward the arguments without iteration.
                self.get_var("%restargs")?;
            }
            _ => self.spread_list(args.iter().map(Some))?,
        }
        let nt = self.resolve_fn_local("%nt").unwrap();
        self.emit(Op::GetEnv(nt.0, nt.1));
        self.emit(Op::SuperCall);
        let th = self.resolve_fn_local("%this").unwrap();
        self.emit(Op::Dup);
        self.emit(Op::InitThis(th.0, th.1));
        let fnb = self.resolve_fn_local("%fn").unwrap();
        self.emit(Op::GetEnv(fnb.0, fnb.1));
        self.emit(Op::Swap);
        self.emit(Op::InitFields);
        Ok(())
    }

    /// PrivateMethodOrAccessorAdd for one private name onto `this` (or the value on the
    /// stack when `target_on_stack`). kind: 0 method, 1 getter only, 2 setter only, 3 both.
    fn private_method_add(
        &mut self,
        n: &str,
        kind: u8,
        target_on_stack: Option<()>,
    ) -> CResult<()> {
        if target_on_stack.is_none() {
            self.this_value()?;
        }
        self.get_var(&format!("#{n}"))?;
        if kind == 0 {
            self.get_var(&format!("%pm#{n}"))?;
            self.emit(Op::PrivateAddMethod);
        } else {
            if kind & 1 != 0 {
                self.get_var(&format!("%pg#{n}"))?;
            } else {
                self.emit(Op::Undef);
            }
            if kind & 2 != 0 {
                self.get_var(&format!("%ps#{n}"))?;
            } else {
                self.emit(Op::Undef);
            }
            self.emit(Op::PrivateAddAccessor);
        }
        Ok(())
    }

    /// ClassDefinitionEvaluation (15.7.14). Leaves the constructor on the stack.
    fn class(&mut self, c: &Class, name_override: Option<&str>) -> CResult<()> {
        let class_name = c.name.as_deref().or(name_override).unwrap_or("");
        // Private names and their method kinds (0 method, bit 1 getter, bit 2 setter).
        let mut privates: Vec<(String, bool, Option<u8>)> = vec![];
        let mut fk = 0usize;
        let mut scope: Vec<(String, Kind)> = vec![];
        if let Some(n) = &c.name {
            scope.push((n.clone(), Kind::Const));
        }
        for el in &c.elements {
            match el {
                ClassElement::Method {
                    key: ClassKey::Private(n),
                    kind,
                    is_static,
                    ..
                } => {
                    let bit = match kind {
                        PropKind::Get => 1,
                        PropKind::Set => 2,
                        _ => 0,
                    };
                    match privates.iter_mut().find(|(x, _, _)| x == n) {
                        Some((_, _, Some(k))) => *k |= bit,
                        _ => privates.push((n.clone(), *is_static, Some(bit))),
                    }
                }
                ClassElement::Field {
                    key: ClassKey::Private(n),
                    is_static,
                    ..
                } => privates.push((n.clone(), *is_static, None)),
                ClassElement::Field {
                    key: ClassKey::Computed(_),
                    ..
                } => {
                    scope.push((format!("%fk{fk}"), Kind::Let));
                    fk += 1;
                }
                _ => {}
            }
        }
        for (n, _, kind) in &privates {
            scope.push((format!("#{n}"), Kind::Const));
            match kind {
                Some(0) => scope.push((format!("%pm#{n}"), Kind::Let)),
                Some(k) => {
                    if k & 1 != 0 {
                        scope.push((format!("%pg#{n}"), Kind::Let));
                    }
                    if k & 2 != 0 {
                        scope.push((format!("%ps#{n}"), Kind::Let));
                    }
                }
                None => {}
            }
        }
        self.push_block_scope(scope);
        for (n, _, _) in &privates {
            let k = self.konst(&format!("#{n}"));
            self.emit(Op::NewPrivateName(k));
            self.init_var(&format!("#{n}"))?;
        }
        match &c.heritage {
            Some(h) => self.expr(h)?,
            None => {
                self.emit(Op::Hole);
            }
        }
        let derived = c.heritage.is_some();
        let ctor = match &c.ctor {
            Some(f) => {
                let mut g = (**f).clone();
                g.name = Some(class_name.to_string());
                g
            }
            None => Function {
                name: Some(class_name.to_string()),
                params: vec![],
                rest: derived.then(|| Pattern::Ident("%restargs".into())),
                body: if derived {
                    vec![Stmt::Expr(Expr::SuperCall(vec![Expr::Spread(Box::new(
                        Expr::Ident("%restargs".into()),
                    ))]))]
                } else {
                    vec![]
                },
                arrow: false,
                strict: true,
                binds_self: false,
                generator: false,
                is_async: false,
                method: true,
            },
        };
        let inst_methods: Vec<(String, u8)> = privates
            .iter()
            .filter(|(_, st, k)| !st && k.is_some())
            .map(|(n, _, k)| {
                (
                    n.clone(),
                    match k {
                        Some(0) => 0,
                        Some(k) => *k,
                        None => unreachable!(),
                    },
                )
            })
            .collect();
        self.classes.push(ClassCtx {
            instance_private_methods: inst_methods.clone(),
        });
        self.next_ctor = Some(derived);
        let ci = self.function(&ctor);
        let ci = match ci {
            Ok(i) => i,
            Err(e) => {
                self.classes.pop();
                return Err(e);
            }
        };
        self.emit(Op::Closure(ci));
        self.emit(Op::MakeClass);
        // [ctor proto]
        let mut instance_fields: Vec<Stmt> = vec![];
        let mut static_items: Vec<Stmt> = vec![];
        let mut fk = 0usize;
        for el in &c.elements {
            match el {
                ClassElement::Method {
                    key,
                    func,
                    kind,
                    is_static,
                } => {
                    let kcode = match kind {
                        PropKind::Get => 1,
                        PropKind::Set => 2,
                        _ => 0,
                    };
                    if let ClassKey::Private(n) = key {
                        self.emit(Op::Pick(if *is_static { 1 } else { 0 }));
                        let idx = self.function(func)?;
                        self.emit(Op::Closure(idx));
                        self.emit(Op::SetHome);
                        let b = match kcode {
                            1 => format!("%pg#{n}"),
                            2 => format!("%ps#{n}"),
                            _ => format!("%pm#{n}"),
                        };
                        self.init_var(&b)?;
                        continue;
                    }
                    self.emit(Op::Pick(if *is_static { 1 } else { 0 }));
                    match key {
                        ClassKey::Named(k) => {
                            let k = self.konst16(k.clone());
                            self.emit(Op::Const(k));
                        }
                        ClassKey::Computed(e) => {
                            self.expr(e)?;
                            self.emit(Op::ToKey);
                        }
                        ClassKey::Private(_) => unreachable!(),
                    }
                    let idx = self.function(func)?;
                    self.emit(Op::Closure(idx));
                    self.emit(Op::DefineMethod(kcode, false));
                    self.emit(Op::Pop);
                }
                ClassElement::Field {
                    key,
                    value,
                    is_static,
                } => {
                    let fkey = match key {
                        ClassKey::Named(k) => FieldKey::Named(k.clone()),
                        ClassKey::Private(n) => FieldKey::Private(n.clone()),
                        ClassKey::Computed(e) => {
                            self.expr(e)?;
                            self.emit(Op::ToKey);
                            let b = format!("%fk{fk}");
                            fk += 1;
                            self.init_var(&b)?;
                            FieldKey::Binding(b)
                        }
                    };
                    let s = Stmt::Expr(Expr::FieldDefine(fkey, value.clone().map(Box::new)));
                    if *is_static {
                        static_items.push(s);
                    } else {
                        instance_fields.push(s);
                    }
                }
                ClassElement::StaticBlock(f) => {
                    let arrow = Function {
                        name: None,
                        params: vec![],
                        rest: None,
                        body: f.body.clone(),
                        arrow: true,
                        strict: true,
                        binds_self: false,
                        generator: false,
                        is_async: false,
                        method: false,
                    };
                    static_items.push(Stmt::Expr(Expr::Call(
                        Box::new(Expr::Function(Rc::new(arrow))),
                        vec![],
                    )));
                }
            }
        }
        if !instance_fields.is_empty() || !inst_methods.is_empty() {
            let mut body = vec![];
            if !inst_methods.is_empty() {
                body.push(Stmt::Expr(Expr::PrivateMethodsInstall));
            }
            body.extend(instance_fields);
            let init = synthetic_method("<instance_fields_initializer>", body);
            let idx = self.function(&init)?;
            self.emit(Op::Closure(idx));
            self.emit(Op::AttachFields);
        }
        self.classes.pop();
        self.emit(Op::Pop); // proto
        if let Some(n) = &c.name {
            self.emit(Op::Dup);
            self.init_var(n)?;
        }
        // Static private methods, then static fields and blocks in order.
        for (n, st, k) in &privates {
            if let (true, Some(k)) = (st, k) {
                self.emit(Op::Dup);
                self.private_method_add(n, *k, Some(()))?;
            }
        }
        if !static_items.is_empty() {
            let init = synthetic_method("<static_initializer>", static_items);
            let idx = self.function(&init)?;
            self.emit(Op::Closure(idx));
            self.emit(Op::RunStaticInit);
        }
        self.pop_block_scope();
        Ok(())
    }

    /// After a suspension point: [v mode] -> [v], or throw / run the return path.
    /// Push [f this] for a call whose callee is `f` (member callees supply `this`).
    fn callee_this(&mut self, f: &Expr) -> CResult<()> {
        match f {
            Expr::Member(o, p) => {
                self.expr(o)?;
                self.emit(Op::Dup);
                let k = self.konst(p);
                self.emit(Op::GetProp(k));
                self.emit(Op::Swap);
            }
            Expr::OptMember(o, p) => {
                self.expr(o)?;
                self.opt_check(0, 1);
                self.emit(Op::Dup);
                let k = self.konst(p);
                self.emit(Op::GetProp(k));
                self.emit(Op::Swap);
            }
            Expr::PrivateMember(o, n) | Expr::OptPrivate(o, n) => {
                self.expr(o)?;
                if matches!(f, Expr::OptPrivate(..)) {
                    self.opt_check(0, 1);
                }
                self.emit(Op::Dup);
                self.get_var(&format!("#{n}"))?;
                self.emit(Op::GetPrivate);
                self.emit(Op::Swap);
            }
            t @ (Expr::SuperMember(_) | Expr::SuperIndex(_)) => {
                // [this] [this key base] -> [this f] -> [f this]
                self.this_value()?;
                self.ref_push(t)?;
                self.emit(Op::SuperGet);
                self.emit(Op::Swap);
            }
            Expr::Index(o, i) | Expr::OptIndex(o, i) => {
                self.expr(o)?;
                if matches!(f, Expr::OptIndex(..)) {
                    self.opt_check(0, 1);
                }
                self.emit(Op::Dup);
                self.expr(i)?;
                self.emit(Op::GetIndex);
                self.emit(Op::Swap);
            }
            // `(a?.b)()` keeps `a` as the receiver; a short-circuit calls undefined.
            Expr::Optional(x) => {
                self.f().opt_pads.push(vec![]);
                self.callee_this(x)?;
                self.finish_optional(&[Op::Undef, Op::Undef]);
            }
            f => {
                self.expr(f)?;
                self.emit(Op::Undef);
            }
        }
        Ok(())
    }

    fn call_args(&mut self, args: &[Expr], desc: u32) -> CResult<()> {
        if args.iter().any(|a| matches!(a, Expr::Spread(_))) {
            self.spread_list(args.iter().map(Some))?;
            self.emit(Op::CallArray(desc));
        } else {
            for a in args {
                self.expr(a)?;
            }
            self.emit(Op::Call(args.len() as u16, desc));
        }
        Ok(())
    }

    /// Short-circuit the innermost optional chain when the value `depth` below the top is
    /// null/undefined, dropping `pops` chain values.
    fn opt_check(&mut self, depth: u8, pops: u8) {
        let j = self.emit(Op::JumpIfNullish(0, depth));
        self.f()
            .opt_pads
            .last_mut()
            .expect("optional link outside an optional chain")
            .push((j, pops));
    }

    /// End an optional chain: landing pads drop the chain values and push `short`.
    fn finish_optional(&mut self, short: &[Op]) {
        let pads = self.f().opt_pads.pop().expect("optional chain");
        if pads.is_empty() {
            return;
        }
        let over = self.emit(Op::Jump(0));
        let mut to_common = vec![];
        for (j, pops) in pads {
            let h = self.here();
            self.patch(j, h);
            for _ in 0..pops {
                self.emit(Op::Pop);
            }
            to_common.push(self.emit(Op::Jump(0)));
        }
        let common = self.here();
        for j in to_common {
            self.patch(j, common);
        }
        for op in short {
            self.emit(*op);
        }
        let end = self.here();
        self.patch(over, end);
    }

    /// AsyncIteratorClose with a normal completion: [rec] -> [].
    fn emit_async_close(&mut self) -> CResult<()> {
        let skip = self.emit(Op::AsyncIterCloseCall(0));
        self.emit(Op::Await);
        self.emit(Op::AwaitResume);
        self.emit(Op::AsyncIterCloseCheck);
        let s = self.here();
        self.patch(skip, s);
        Ok(())
    }

    fn emit_resume(&mut self) -> CResult<()> {
        let d = self.emit(Op::ResumeDispatch(0));
        let j = self.emit(Op::Jump(0));
        let ret = self.here();
        self.patch(d, ret);
        self.unwind_to(0, true)?;
        self.emit_return()?;
        let cont = self.here();
        self.patch(j, cont);
        Ok(())
    }

    /// Build an Array from elements that may include spreads and holes.
    fn spread_list<'a>(&mut self, xs: impl Iterator<Item = Option<&'a Expr>>) -> CResult<()> {
        self.emit(Op::Array(0));
        for x in xs {
            match x {
                None => {
                    self.emit(Op::ArrayHole);
                }
                Some(Expr::Spread(e)) => {
                    self.expr(e)?;
                    self.emit(Op::ArraySpread);
                }
                Some(e) => {
                    self.expr(e)?;
                    self.emit(Op::ArrayPush);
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
                    self.named_expr(v, &Pattern::Ident(n.clone()))?;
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
            t => return self.ref_assign(op, t, v),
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

/// Human-readable bytecode listing (debugging aid for `aeris-js --disasm`).
pub fn disassemble(f: &FuncCode, out: &mut dyn FnMut(String)) {
    out(format!(
        "function {:?} (params {}, slots {})",
        f.name, f.nparams, f.nslots
    ));
    for (i, op) in f.code.ops.iter().enumerate() {
        out(format!("  {i:4} {op:?}"));
    }
    for g in &f.code.functions {
        disassemble(g, out);
    }
}

fn synthetic_method(name: &str, body: Vec<Stmt>) -> Function {
    Function {
        name: Some(name.into()),
        params: vec![],
        rest: None,
        body,
        arrow: false,
        strict: true,
        binds_self: false,
        generator: false,
        is_async: false,
        method: true,
    }
}

/// Anonymous function or class definition (IsAnonymousFunctionDefinition).
fn anonymous_fn(e: &Expr) -> bool {
    match e {
        Expr::Function(f) => f.name.is_none(),
        Expr::Class(c) => c.name.is_none(),
        _ => false,
    }
}

// ---------- direct eval detection ----------

/// True if the statements contain a call `eval(...)` outside nested functions.
pub fn contains_direct_eval(stmts: &[Stmt]) -> bool {
    stmts.iter().any(stmt_eval)
}

fn params_have_eval(f: &Function) -> bool {
    f.params
        .iter()
        .any(|(p, d)| pat_eval(p) || d.as_ref().is_some_and(expr_eval))
        || f.rest.as_ref().is_some_and(pat_eval)
}

fn pat_eval(p: &Pattern) -> bool {
    match p {
        Pattern::Ident(_) => false,
        Pattern::Target(e) => expr_eval(e),
        Pattern::Array { elems, rest } => {
            elems
                .iter()
                .flatten()
                .any(|(p, d)| pat_eval(p) || d.as_ref().is_some_and(expr_eval))
                || rest.as_deref().is_some_and(pat_eval)
        }
        Pattern::Object { props, rest } => {
            props.iter().any(|(k, p, d)| {
                matches!(k, PropKey::Computed(e) if expr_eval(e))
                    || pat_eval(p)
                    || d.as_ref().is_some_and(expr_eval)
            }) || rest.as_deref().is_some_and(pat_eval)
        }
    }
}

fn stmt_eval(s: &Stmt) -> bool {
    match s {
        Stmt::Var(_, ds) => ds
            .iter()
            .any(|(p, i)| pat_eval(p) || i.as_ref().is_some_and(expr_eval)),
        Stmt::Function(_) | Stmt::Empty | Stmt::Break(_) | Stmt::Continue(_) => false,
        Stmt::Expr(e) | Stmt::Throw(e) => expr_eval(e),
        Stmt::If(c, t, e) => expr_eval(c) || stmt_eval(t) || e.as_deref().is_some_and(stmt_eval),
        Stmt::While(c, b) | Stmt::DoWhile(b, c) => expr_eval(c) || stmt_eval(b),
        Stmt::For {
            init,
            test,
            update,
            body,
        } => {
            init.as_deref().is_some_and(stmt_eval)
                || test.as_ref().is_some_and(expr_eval)
                || update.as_ref().is_some_and(expr_eval)
                || stmt_eval(body)
        }
        Stmt::ForIn {
            left, right, body, ..
        } => {
            let l = match left {
                ForLeft::Decl(_, p) | ForLeft::Pattern(p) => pat_eval(p),
            };
            l || expr_eval(right) || stmt_eval(body)
        }
        Stmt::Labeled(_, b) => stmt_eval(b),
        Stmt::Return(v) => v.as_ref().is_some_and(expr_eval),
        Stmt::Try {
            block,
            param,
            handler,
            finalizer,
        } => {
            contains_direct_eval(block)
                || param.as_ref().is_some_and(pat_eval)
                || handler.as_deref().is_some_and(contains_direct_eval)
                || finalizer.as_deref().is_some_and(contains_direct_eval)
        }
        Stmt::Switch(d, cases) => {
            expr_eval(d)
                || cases
                    .iter()
                    .any(|(t, b)| t.as_ref().is_some_and(expr_eval) || contains_direct_eval(b))
        }
        Stmt::Class(c) => class_eval(c),
        Stmt::Block(b) => contains_direct_eval(b),
    }
}

fn class_eval(c: &Class) -> bool {
    c.heritage.as_deref().is_some_and(expr_eval)
        || c.elements.iter().any(|e| match e {
            ClassElement::Method {
                key: ClassKey::Computed(k),
                ..
            }
            | ClassElement::Field {
                key: ClassKey::Computed(k),
                ..
            } => expr_eval(k),
            _ => false,
        })
}

fn expr_eval(e: &Expr) -> bool {
    match e {
        Expr::Call(f, args) => {
            matches!(&**f, Expr::Ident(n) if n == "eval")
                || expr_eval(f)
                || args.iter().any(expr_eval)
        }
        Expr::Function(_) => false,
        Expr::Class(c) => class_eval(c),
        Expr::Template(_, xs) | Expr::Seq(xs) => xs.iter().any(expr_eval),
        Expr::Array(xs, _) => xs.iter().flatten().any(expr_eval),
        Expr::Object(ps) => ps
            .iter()
            .any(|p| expr_eval(&p.value) || matches!(&p.key, PropKey::Computed(k) if expr_eval(k))),
        Expr::Unary(_, a)
        | Expr::Spread(a)
        | Expr::Await(a)
        | Expr::Member(a, _)
        | Expr::PrivateMember(a, _)
        | Expr::PrivateIn(_, a)
        | Expr::SuperIndex(a)
        | Expr::CoverInit(_, a) => expr_eval(a),
        Expr::Update { target, .. } => expr_eval(target),
        Expr::Binary(_, a, b)
        | Expr::Logical(_, a, b)
        | Expr::Assign(_, a, b)
        | Expr::Index(a, b) => expr_eval(a) || expr_eval(b),
        Expr::Cond(a, b, c) => expr_eval(a) || expr_eval(b) || expr_eval(c),
        Expr::New(f, args) => expr_eval(f) || args.iter().any(expr_eval),
        Expr::SuperCall(args) => args.iter().any(expr_eval),
        Expr::AssignPattern(p, v) => pat_eval(p) || expr_eval(v),
        Expr::Yield(a, _) => a.as_deref().is_some_and(expr_eval),
        Expr::FieldDefine(_, v) => v.as_deref().is_some_and(expr_eval),
        Expr::TaggedTemplate(f, _, xs) | Expr::OptCall(f, xs) => {
            expr_eval(f) || xs.iter().any(expr_eval)
        }
        Expr::Optional(a) | Expr::OptMember(a, _) | Expr::OptPrivate(a, _) => expr_eval(a),
        Expr::OptIndex(a, b) => expr_eval(a) || expr_eval(b),
        _ => false,
    }
}

// ---------- dynamic code entry points ----------

fn new_compiler() -> Compiler {
    Compiler {
        fns: vec![],
        script_lex: Default::default(),
        classes: vec![],
        next_ctor: None,
        module_imports: HashMap::new(),
    }
}

fn wrap_code(name: &str, nslots: usize, strict: bool, tdz: Vec<u16>, code: Code) -> FuncCode {
    FuncCode {
        name: name.into(),
        nparams: 0,
        nslots,
        arrow: true,
        strict,
        length: 0,
        rest_slot: None,
        arguments_slot: None,
        arguments_map: None,
        generator: false,
        is_async: false,
        constructable: false,
        class_ctor: false,
        derived: false,
        self_slot: None,
        tdz_slots: tdz,
        code,
    }
}

/// CreateDynamicFunction (20.2.1.1.1): a function created in the global scope. The returned
/// code evaluates to the function object.
pub fn compile_dynamic_function(f: &Function) -> CResult<Rc<FuncCode>> {
    let mut c = new_compiler();
    c.fns.push(Fn::new(false, true));
    c.f().scopes.push(Scope {
        names: HashMap::new(),
        env: true,
    });
    let idx = c.function(f)?;
    c.emit(Op::Closure(idx));
    c.emit(Op::Return);
    let f = c.fns.pop().unwrap();
    Ok(Rc::new(wrap_code(
        "<dynamic function>",
        0,
        false,
        vec![],
        f.code,
    )))
}

/// Eval code (19.2.1.1 PerformEval / EvalDeclarationInstantiation). `cap` is the captured
/// scope chain of a direct eval (None: indirect eval in the global scope).
pub fn compile_eval(p: &Program, cap: Option<&EvalCapture>) -> CResult<Rc<FuncCode>> {
    let mut c = new_compiler();
    let kind_of = |k: u8| match k {
        0 => Kind::Var,
        1 => Kind::Let,
        _ => Kind::Const,
    };
    let at_global = match cap {
        None => true,
        Some(cap) => {
            for cf in &cap.fns {
                let mut f = Fn::new(cf.arrow, cf.is_script);
                f.dynamic = cf.dynamic;
                f.frozen = true;
                for (names, env) in &cf.scopes {
                    f.scopes.push(Scope {
                        names: names
                            .iter()
                            .map(|(n, s, k)| (n.clone(), (*s, kind_of(*k))))
                            .collect(),
                        env: *env,
                    });
                }
                c.fns.push(f);
            }
            // Eval in script top-level code (outside any function or block): var scope is global.
            cap.fns.len() == 1
        }
    };
    // The eval code's own environment: lexical declarations, completion value, and (strict
    // or function-level sloppy) var declarations.
    let mut ev = Fn::new(true, false);
    ev.dynamic = true;
    ev.completion = true;
    let lex = lexical_decls(&p.body, false);
    let mut vars = vec![];
    collect_vars(&p.body, &mut vars);
    let fn_decls: Vec<&Rc<Function>> = p
        .body
        .iter()
        .filter_map(|s| match s {
            Stmt::Function(f) => Some(f),
            _ => None,
        })
        .collect();
    let mut names: HashMap<String, (u16, Kind)> = HashMap::new();
    let mut order = 0u16;
    let mut add = |n: &str, k: Kind, names: &mut HashMap<String, (u16, Kind)>| {
        if !names.contains_key(n) {
            names.insert(n.to_string(), (order, k));
            order += 1;
        }
    };
    add("%completion", Kind::Var, &mut names);
    for (n, k) in &lex {
        add(n, *k, &mut names);
    }
    let var_names: Vec<String> = vars
        .iter()
        .cloned()
        .chain(fn_decls.iter().map(|f| f.name.clone().unwrap()))
        .collect();
    if p.strict {
        for v in &var_names {
            add(v, Kind::Var, &mut names);
        }
    }
    let nslots = names.len();
    let tdz: Vec<u16> = names
        .values()
        .filter(|(_, k)| *k != Kind::Var)
        .map(|(s, _)| *s)
        .collect();
    ev.scopes.push(Scope { names, env: true });
    c.fns.push(ev);
    c.emit(Op::Undef);
    c.init_var("%completion")?;
    if !p.strict {
        if at_global {
            let decls = GlobalDecls {
                lex: vec![],
                vars: vars
                    .iter()
                    .filter(|v| {
                        !fn_decls
                            .iter()
                            .any(|f| f.name.as_deref() == Some(v.as_str()))
                    })
                    .map(|v| s16(v).into())
                    .collect(),
                funcs: fn_decls
                    .iter()
                    .map(|f| s16(f.name.as_deref().unwrap()).into())
                    .collect(),
                deletable: true,
            };
            c.f().code.global_decls.push(decls);
            c.emit(Op::GlobalDeclare(0));
        } else {
            // Sloppy direct eval in a function: vars go to the caller's function environment.
            let fn_level = c.fns.len() - 2;
            let fn_level = (0..=fn_level)
                .rev()
                .find(|&i| !c.fns[i].arrow || c.fns[i].is_script)
                .unwrap_or(0);
            // Depth (in environments) from the eval environment to that function's env.
            let mut depth: u16 = 1;
            for f in c.fns[fn_level + 1..c.fns.len() - 1].iter() {
                depth += f.scopes.iter().filter(|s| s.env).count() as u16;
            }
            depth += c.fns[fn_level]
                .scopes
                .iter()
                .skip(1)
                .filter(|s| s.env)
                .count() as u16;
            for v in &var_names {
                let own = c.fns[fn_level].scopes[0].names.contains_key(v);
                // A lexical binding between the eval and the var scope is a redeclaration.
                let lexical_clash = c.fns[fn_level + 1..c.fns.len() - 1]
                    .iter()
                    .flat_map(|f| f.scopes.iter())
                    .chain(c.fns[fn_level].scopes.iter().skip(1))
                    .any(|s| s.names.get(v).is_some_and(|(_, k)| *k != Kind::Var));
                if lexical_clash {
                    return Err(CompileError::SyntaxError(format!(
                        "Identifier '{v}' has already been declared"
                    )));
                }
                if !own {
                    let k = c.konst(v);
                    c.emit(Op::DeclareDynVar(k, depth));
                }
            }
        }
    }
    for f in &fn_decls {
        let idx = c.function(f)?;
        c.emit(Op::Closure(idx));
        let n = f.name.as_deref().unwrap();
        if !p.strict && at_global {
            let k = c.konst(n);
            c.emit(Op::DefineGlobalFunction(k, true));
        } else {
            c.set_var(n)?;
            c.emit(Op::Pop);
        }
    }
    c.stmts(&p.body)?;
    c.get_var("%completion")?;
    c.emit(Op::Return);
    let f = c.fns.pop().unwrap();
    Ok(Rc::new(wrap_code("<eval>", nslots, p.strict, tdz, f.code)))
}

/// Module compilation result: a script whose completion value is the module function
/// `async function(%m0..%mN, %register, %start, %meta, %import)`. Calling it performs
/// instantiation (hoisting; `%register(name, getter)` for each local export) and suspends at
/// `await %start`; resolving `%start` evaluates the body.
pub struct ModuleCode {
    pub code: Rc<FuncCode>,
    /// Requested specifiers in parameter order.
    pub requests: Vec<String>,
    /// Exports needing resolution through other modules (re-exports and exported imports).
    pub indirect: Vec<crate::ast::ExportEntry>,
    /// Local export names (resolved by `%register`).
    pub local: Vec<String>,
    /// Import entries: (specifier, imported name or None for namespace imports).
    pub imports: Vec<(String, Option<String>)>,
}

pub fn compile_module(m: &crate::ast::Module) -> CResult<ModuleCode> {
    use crate::ast::{ExportEntry, ImportName};
    let param_of = |spec: &str| -> String {
        let i = m.requests.iter().position(|r| r == spec).unwrap_or(0);
        format!("%m{i}")
    };
    let mut module_imports = HashMap::new();
    for i in &m.imports {
        let imported = match &i.import {
            ImportName::Namespace => None,
            ImportName::Name(n) => Some(n.clone()),
        };
        module_imports.insert(i.local.clone(), (param_of(&i.module), imported));
    }
    // Exported import bindings are indirect exports (16.2.1.7.1 ParseModule step 10).
    let mut indirect = vec![];
    let mut local = vec![];
    let mut prologue = vec![];
    for e in &m.exports {
        match e {
            ExportEntry::Local { export, local: l } => {
                if let Some(imp) = m.imports.iter().find(|i| &i.local == l) {
                    match &imp.import {
                        ImportName::Name(n) => indirect.push(ExportEntry::Indirect {
                            export: export.clone(),
                            module: imp.module.clone(),
                            import: n.clone(),
                        }),
                        ImportName::Namespace => indirect.push(ExportEntry::StarAs {
                            export: export.clone(),
                            module: imp.module.clone(),
                        }),
                    }
                    continue;
                }
                local.push(export.clone());
                let getter = Function {
                    name: None,
                    params: vec![],
                    rest: None,
                    body: vec![Stmt::Return(Some(Expr::Ident(l.clone())))],
                    arrow: true,
                    strict: true,
                    binds_self: false,
                    generator: false,
                    is_async: false,
                    method: false,
                };
                prologue.push(Stmt::Expr(Expr::Call(
                    Box::new(Expr::Ident("%register".into())),
                    vec![
                        Expr::Str(export.encode_utf16().collect::<Vec<u16>>()),
                        Expr::Function(Rc::new(getter)),
                    ],
                )));
            }
            other => indirect.push(other.clone()),
        }
    }
    prologue.push(Stmt::Expr(Expr::Await(Box::new(Expr::Ident(
        "%start".into(),
    )))));
    prologue.extend(m.body.iter().cloned());
    let mut params: Vec<(Pattern, Option<Expr>)> = (0..m.requests.len())
        .map(|i| (Pattern::Ident(format!("%m{i}")), None))
        .collect();
    for p in ["%register", "%start", "%meta", "%import"] {
        params.push((Pattern::Ident(p.into()), None));
    }
    let f = Function {
        name: Some("<module>".into()),
        params,
        rest: None,
        body: prologue,
        arrow: false,
        strict: true,
        binds_self: false,
        generator: false,
        is_async: true,
        method: false,
    };
    let script = Program {
        body: vec![Stmt::Return(Some(Expr::Function(Rc::new(f))))],
        strict: true,
    };
    let mut c = Compiler {
        fns: vec![Fn::new(false, true)],
        script_lex: Default::default(),
        classes: vec![],
        next_ctor: None,
        module_imports,
    };
    c.f().scopes.push(Scope {
        names: HashMap::new(),
        env: true,
    });
    c.stmts(&script.body)?;
    c.emit(Op::Undef);
    c.emit(Op::Return);
    let fun = c.fns.pop().unwrap();
    Ok(ModuleCode {
        code: Rc::new(FuncCode {
            name: "<module-wrapper>".into(),
            nparams: 0,
            nslots: 0,
            arrow: false,
            strict: true,
            length: 0,
            rest_slot: None,
            arguments_slot: None,
            arguments_map: None,
            generator: false,
            is_async: false,
            constructable: false,
            class_ctor: false,
            derived: false,
            self_slot: None,
            tdz_slots: vec![],
            code: fun.code,
        }),
        requests: m.requests.clone(),
        indirect,
        local,
        imports: m
            .imports
            .iter()
            .map(|i| {
                (
                    i.module.clone(),
                    match &i.import {
                        ImportName::Name(n) => Some(n.clone()),
                        ImportName::Namespace => None,
                    },
                )
            })
            .collect(),
    })
}
