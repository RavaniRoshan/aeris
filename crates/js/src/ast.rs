//! AST for the supported ECMAScript subset.
use crate::JsStr;
use std::rc::Rc;

/// A template literal's strings for GetTemplateObject (13.2.8.4): cooked (None for a
/// NotEscapeSequence) and raw values. Identity of the Rc is the template's Parse Node.
#[derive(Debug, PartialEq)]
pub struct TemplateSite {
    pub cooked: Vec<Option<JsStr>>,
    pub raw: Vec<JsStr>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VarKind {
    Var,
    Let,
    Const,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PropKey {
    Named(JsStr),
    Computed(Expr),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropKind {
    Init,
    Get,
    Set,
    /// `...expr` in an object literal (value holds the expression; key is unused).
    Spread,
}

/// Binding or assignment pattern (ECMA-262 14.3.3, 13.15.5).
#[derive(Debug, Clone, PartialEq)]
pub enum Pattern {
    Ident(String),
    /// Assignment patterns only: a member expression target.
    Target(Box<Expr>),
    Array {
        elems: Vec<Option<(Pattern, Option<Expr>)>>,
        rest: Option<Box<Pattern>>,
    },
    Object {
        props: Vec<(PropKey, Pattern, Option<Expr>)>,
        rest: Option<Box<Pattern>>,
    },
}

impl Pattern {
    /// BoundNames, in source order.
    pub fn names(&self, out: &mut Vec<String>) {
        match self {
            Pattern::Ident(n) => out.push(n.clone()),
            Pattern::Target(_) => {}
            Pattern::Array { elems, rest } => {
                for (p, _) in elems.iter().flatten() {
                    p.names(out);
                }
                if let Some(r) = rest {
                    r.names(out);
                }
            }
            Pattern::Object { props, rest } => {
                for (_, p, _) in props {
                    p.names(out);
                }
                if let Some(r) = rest {
                    r.names(out);
                }
            }
        }
    }
    pub fn bound_names(&self) -> Vec<String> {
        let mut v = vec![];
        self.names(&mut v);
        v
    }
}

/// Class element key (15.7).
#[derive(Debug, Clone, PartialEq)]
pub enum ClassKey {
    Named(JsStr),
    Computed(Expr),
    /// `#name` (stored without the `#`).
    Private(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum ClassElement {
    Method {
        key: ClassKey,
        func: Rc<Function>,
        kind: PropKind,
        is_static: bool,
    },
    Field {
        key: ClassKey,
        value: Option<Expr>,
        is_static: bool,
    },
    StaticBlock(Rc<Function>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Class {
    pub name: Option<String>,
    pub heritage: Option<Box<Expr>>,
    /// Explicit `constructor(...) {}` if present.
    pub ctor: Option<Rc<Function>>,
    pub elements: Vec<ClassElement>,
}

/// Field key after class definition evaluation (compiler-synthesized initializers).
#[derive(Debug, Clone, PartialEq)]
pub enum FieldKey {
    Named(JsStr),
    /// Computed key stored in a hidden class-scope binding.
    Binding(String),
    Private(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum ForLeft {
    Decl(VarKind, Pattern),
    Pattern(Pattern),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Prop {
    pub key: PropKey,
    pub value: Expr,
    pub kind: PropKind,
    /// MethodDefinition syntax (`m() {}`), not valid as a destructuring target.
    pub method: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Function {
    pub name: Option<String>,
    pub params: Vec<(Pattern, Option<Expr>)>,
    pub rest: Option<Pattern>,
    pub body: Vec<Stmt>,
    pub arrow: bool,
    pub strict: bool,
    /// Named function expressions bind their own name inside the body.
    pub binds_self: bool,
    pub generator: bool,
    pub is_async: bool,
    /// Method definitions, getters and setters: not constructors, no `prototype`.
    pub method: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Num(f64),
    Big(crate::bigint::BigInt),
    Str(JsStr),
    /// quasis.len() == exprs.len() + 1
    Template(Vec<JsStr>, Vec<Expr>),
    Bool(bool),
    Null,
    Ident(String),
    This,
    /// Elements (None = hole); flag: a spread element was followed by a comma.
    Array(Vec<Option<Expr>>, bool),
    Object(Vec<Prop>),
    Function(Rc<Function>),
    Unary(&'static str, Box<Expr>),
    Update {
        op: &'static str,
        prefix: bool,
        target: Box<Expr>,
    },
    Binary(&'static str, Box<Expr>, Box<Expr>),
    Logical(&'static str, Box<Expr>, Box<Expr>),
    Assign(&'static str, Box<Expr>, Box<Expr>),
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
    Call(Box<Expr>, Vec<Expr>),
    /// Tagged template: tag, call site (template object source), substitutions.
    TaggedTemplate(Box<Expr>, Rc<TemplateSite>, Vec<Expr>),
    /// OptionalExpression (13.3.9): the extent of a chain's short-circuit.
    Optional(Box<Expr>),
    /// `?.` links: their object short-circuits the enclosing Optional when null/undefined.
    OptMember(Box<Expr>, String),
    OptIndex(Box<Expr>, Box<Expr>),
    OptPrivate(Box<Expr>, String),
    OptCall(Box<Expr>, Vec<Expr>),
    New(Box<Expr>, Vec<Expr>),
    Member(Box<Expr>, String),
    Index(Box<Expr>, Box<Expr>),
    Seq(Vec<Expr>),
    /// `...expr` inside array literals and argument lists.
    Spread(Box<Expr>),
    /// Destructuring assignment `pattern = value`.
    AssignPattern(Box<Pattern>, Box<Expr>),
    /// CoverInitializedName `{ a = 1 }`: only valid once reinterpreted as a pattern.
    CoverInit(String, Box<Expr>),
    /// `yield` / `yield expr` / `yield* expr` (delegate).
    Yield(Option<Box<Expr>>, bool),
    /// `await expr` (async function bodies).
    Await(Box<Expr>),
    /// Regular expression literal: pattern and flags.
    RegExp(JsStr, JsStr),
    Class(Rc<Class>),
    /// `obj.#name`
    PrivateMember(Box<Expr>, String),
    /// `#name in obj`
    PrivateIn(String, Box<Expr>),
    /// `super.name`, `super[expr]`, `super(args)`
    SuperMember(String),
    SuperIndex(Box<Expr>),
    SuperCall(Vec<Expr>),
    NewTarget,
    /// Compiler-synthesized: DefineField(this, key, initializer) (7.3.33).
    FieldDefine(FieldKey, Option<Box<Expr>>),
    /// Compiler-synthesized: PrivateMethodOrAccessorAdd(this, #name) for all private methods.
    PrivateMethodsInstall,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stmt {
    Var(VarKind, Vec<(Pattern, Option<Expr>)>),
    Function(Rc<Function>),
    Expr(Expr),
    If(Expr, Box<Stmt>, Option<Box<Stmt>>),
    While(Expr, Box<Stmt>),
    DoWhile(Box<Stmt>, Expr),
    For {
        init: Option<Box<Stmt>>,
        test: Option<Expr>,
        update: Option<Expr>,
        body: Box<Stmt>,
    },
    ForIn {
        left: ForLeft,
        right: Expr,
        body: Box<Stmt>,
        of: bool,
        /// `for await (... of ...)`.
        is_await: bool,
    },
    Labeled(String, Box<Stmt>),
    Return(Option<Expr>),
    Break(Option<String>),
    Continue(Option<String>),
    Throw(Expr),
    Try {
        block: Vec<Stmt>,
        param: Option<Pattern>,
        handler: Option<Vec<Stmt>>,
        finalizer: Option<Vec<Stmt>>,
    },
    Switch(Expr, Vec<(Option<Expr>, Vec<Stmt>)>),
    Class(Rc<Class>),
    Block(Vec<Stmt>),
    Empty,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    pub body: Vec<Stmt>,
    pub strict: bool,
}

// ---------- S-expression printer (tests, CLI --ast) ----------

pub fn str_lit(s: &[u16]) -> String {
    let mut o = String::from("\"");
    for &u in s {
        match u {
            10 => o.push_str("\\n"),
            34 => o.push_str("\\\""),
            92 => o.push_str("\\\\"),
            0x20..=0x7e => o.push(u as u8 as char),
            _ => o.push_str(&format!("\\u{{{u:x}}}")),
        }
    }
    o.push('"');
    o
}

fn num(n: f64) -> String {
    crate::value::number_to_string(n)
}

fn e(x: &Expr) -> String {
    match x {
        Expr::Num(n) => num(*n),
        Expr::Big(b) => format!("{}n", b.to_string_radix(10)),
        Expr::Str(s) => str_lit(s),
        Expr::Template(q, xs) => {
            let mut parts = vec![];
            for (i, s) in q.iter().enumerate() {
                parts.push(str_lit(s));
                if let Some(x) = xs.get(i) {
                    parts.push(e(x));
                }
            }
            format!("(tpl {})", parts.join(" "))
        }
        Expr::Bool(b) => b.to_string(),
        Expr::Null => "null".into(),
        Expr::Ident(i) => i.clone(),
        Expr::This => "this".into(),
        Expr::Array(xs, _) => {
            let p: Vec<String> = xs
                .iter()
                .map(|x| x.as_ref().map(e).unwrap_or_else(|| "hole".into()))
                .collect();
            format!("(arr {})", p.join(" "))
        }
        Expr::Object(ps) => {
            let p: Vec<String> = ps
                .iter()
                .map(|p| {
                    let tag = match p.kind {
                        PropKind::Init => "",
                        PropKind::Get => "get ",
                        PropKind::Set => "set ",
                        PropKind::Spread => return format!("(... {})", e(&p.value)),
                    };
                    match &p.key {
                        PropKey::Named(k) => {
                            format!("({tag}{} {})", String::from_utf16_lossy(k), e(&p.value))
                        }
                        PropKey::Computed(k) => format!("({tag}[{}] {})", e(k), e(&p.value)),
                    }
                })
                .collect();
            format!("(obj {})", p.join(" "))
        }
        Expr::Function(f) => func(f),
        Expr::Unary(op, a) => format!("({op} {})", e(a)),
        Expr::Update { op, prefix, target } => format!(
            "({}{op} {})",
            if *prefix { "pre" } else { "post" },
            e(target)
        ),
        Expr::Binary(op, a, b) | Expr::Logical(op, a, b) | Expr::Assign(op, a, b) => {
            format!("({op} {} {})", e(a), e(b))
        }
        Expr::Cond(a, b, c) => format!("(? {} {} {})", e(a), e(b), e(c)),
        Expr::TaggedTemplate(f, site, xs) => {
            let mut s = format!("(tagged {}", e(f));
            for r in &site.raw {
                s.push(' ');
                s.push_str(&str_lit(r));
            }
            for a in xs {
                s.push(' ');
                s.push_str(&e(a));
            }
            s + ")"
        }
        Expr::Optional(x) => format!("(optional {})", e(x)),
        Expr::OptMember(o, p) => format!("(?. {} {p})", e(o)),
        Expr::OptIndex(o, i) => format!("(?.[] {} {})", e(o), e(i)),
        Expr::OptPrivate(o, n) => format!("(?. {} #{n})", e(o)),
        Expr::OptCall(f, args) => {
            let mut s = format!("(?.call {}", e(f));
            for a in args {
                s.push(' ');
                s.push_str(&e(a));
            }
            s + ")"
        }
        Expr::Call(f, args) => {
            let mut s = format!("(call {}", e(f));
            for a in args {
                s.push(' ');
                s.push_str(&e(a));
            }
            s + ")"
        }
        Expr::New(f, args) => {
            let mut s = format!("(new {}", e(f));
            for a in args {
                s.push(' ');
                s.push_str(&e(a));
            }
            s + ")"
        }
        Expr::Member(o, p) => format!("(. {} {p})", e(o)),
        Expr::Index(o, p) => format!("(index {} {})", e(o), e(p)),
        Expr::Seq(xs) if xs.len() == 1 => e(&xs[0]),
        Expr::Seq(xs) => format!("(seq {})", xs.iter().map(e).collect::<Vec<_>>().join(" ")),
        Expr::Spread(x) => format!("(... {})", e(x)),
        Expr::AssignPattern(p, v) => format!("(= {} {})", pat(p), e(v)),
        Expr::CoverInit(n, d) => format!("(cover {n} {})", e(d)),
        Expr::Await(a) => format!("(await {})", e(a)),
        Expr::RegExp(p, f) => format!("(regexp {} {})", str_lit(p), str_lit(f)),
        Expr::Class(c) => class(c),
        Expr::PrivateMember(o, n) => format!("(. {} #{n})", e(o)),
        Expr::PrivateIn(n, o) => format!("(in #{n} {})", e(o)),
        Expr::SuperMember(n) => format!("(. super {n})"),
        Expr::SuperIndex(k) => format!("(index super {})", e(k)),
        Expr::SuperCall(a) => format!(
            "(call super{})",
            a.iter().map(|x| format!(" {}", e(x))).collect::<String>()
        ),
        Expr::NewTarget => "new.target".into(),
        Expr::FieldDefine(..) | Expr::PrivateMethodsInstall => "(internal)".into(),
        Expr::Yield(a, d) => {
            let kw = if *d { "yield*" } else { "yield" };
            match a {
                Some(a) => format!("({kw} {})", e(a)),
                None => format!("({kw})"),
            }
        }
    }
}

fn class(c: &Class) -> String {
    let key = |k: &ClassKey| match k {
        ClassKey::Named(n) => String::from_utf16_lossy(n),
        ClassKey::Computed(x) => format!("[{}]", e(x)),
        ClassKey::Private(n) => format!("#{n}"),
    };
    let mut parts = vec![c.name.clone().unwrap_or_else(|| "-".into())];
    if let Some(h) = &c.heritage {
        parts.push(format!("(extends {})", e(h)));
    }
    if let Some(f) = &c.ctor {
        parts.push(format!("(constructor {})", func(f)));
    }
    for el in &c.elements {
        parts.push(match el {
            ClassElement::Method {
                key: k,
                func: f,
                kind,
                is_static,
            } => format!(
                "({}{}method {} {})",
                if *is_static { "static " } else { "" },
                match kind {
                    PropKind::Get => "get ",
                    PropKind::Set => "set ",
                    _ => "",
                },
                key(k),
                func(f)
            ),
            ClassElement::Field {
                key: k,
                value,
                is_static,
            } => format!(
                "({}field {}{})",
                if *is_static { "static " } else { "" },
                key(k),
                value
                    .as_ref()
                    .map(|v| format!(" {}", e(v)))
                    .unwrap_or_default()
            ),
            ClassElement::StaticBlock(f) => format!("(static{})", body(&f.body)),
        });
    }
    format!("(class {})", parts.join(" "))
}

fn pat(p: &Pattern) -> String {
    let dflt = |p: &Pattern, d: &Option<Expr>| match d {
        Some(d) => format!("(= {} {})", pat(p), e(d)),
        None => pat(p),
    };
    match p {
        Pattern::Ident(n) => n.clone(),
        Pattern::Target(x) => e(x),
        Pattern::Array { elems, rest } => {
            let mut v: Vec<String> = elems
                .iter()
                .map(|x| match x {
                    Some((p, d)) => dflt(p, d),
                    None => "hole".into(),
                })
                .collect();
            if let Some(r) = rest {
                v.push(format!("(... {})", pat(r)));
            }
            format!("[{}]", v.join(" "))
        }
        Pattern::Object { props, rest } => {
            let mut v: Vec<String> = props
                .iter()
                .map(|(k, p, d)| {
                    let k = match k {
                        PropKey::Named(k) => String::from_utf16_lossy(k),
                        PropKey::Computed(k) => format!("[{}]", e(k)),
                    };
                    format!("({k} {})", dflt(p, d))
                })
                .collect();
            if let Some(r) = rest {
                v.push(format!("(... {})", pat(r)));
            }
            format!("{{{}}}", v.join(" "))
        }
    }
}

fn params(ps: &[(Pattern, Option<Expr>)], rest: &Option<Pattern>) -> String {
    let mut p: Vec<String> = ps
        .iter()
        .map(|(n, d)| match d {
            Some(d) => format!("({} {})", pat(n), e(d)),
            None => pat(n),
        })
        .collect();
    if let Some(r) = rest {
        p.push(format!("(... {})", pat(r)));
    }
    format!("({})", p.join(" "))
}

fn body(b: &[Stmt]) -> String {
    b.iter().map(|x| format!(" {}", s(x))).collect()
}

fn func(f: &Function) -> String {
    if f.arrow {
        format!("(arrow {}{})", params(&f.params, &f.rest), body(&f.body))
    } else {
        format!(
            "({}function{} {} {}{})",
            if f.is_async { "async " } else { "" },
            if f.generator { "*" } else { "" },
            f.name.as_deref().unwrap_or("-"),
            params(&f.params, &f.rest),
            body(&f.body)
        )
    }
}

fn s(x: &Stmt) -> String {
    let opt = |o: &Option<Expr>| o.as_ref().map(e).unwrap_or_else(|| "-".into());
    match x {
        Stmt::Var(k, ds) => {
            let kw = match k {
                VarKind::Var => "var",
                VarKind::Let => "let",
                VarKind::Const => "const",
            };
            let d: Vec<String> = ds
                .iter()
                .map(|(n, i)| match i {
                    Some(i) => format!("({} {})", pat(n), e(i)),
                    None => format!("({})", pat(n)),
                })
                .collect();
            format!("({kw} {})", d.join(" "))
        }
        Stmt::Function(f) => func(f),
        Stmt::Expr(x) => format!("(expr {})", e(x)),
        Stmt::If(c, t, f) => match f {
            Some(f) => format!("(if {} {} {})", e(c), s(t), s(f)),
            None => format!("(if {} {})", e(c), s(t)),
        },
        Stmt::While(c, b) => format!("(while {} {})", e(c), s(b)),
        Stmt::DoWhile(b, c) => format!("(do {} {})", s(b), e(c)),
        Stmt::For {
            init,
            test,
            update,
            body,
        } => format!(
            "(for {} {} {} {})",
            init.as_ref().map(|i| s(i)).unwrap_or_else(|| "-".into()),
            opt(test),
            opt(update),
            s(body)
        ),
        Stmt::Return(v) => match v {
            Some(v) => format!("(return {})", e(v)),
            None => "(return)".into(),
        },
        Stmt::Break(l) => match l {
            Some(l) => format!("(break {l})"),
            None => "(break)".into(),
        },
        Stmt::Continue(l) => match l {
            Some(l) => format!("(continue {l})"),
            None => "(continue)".into(),
        },
        Stmt::Labeled(l, b) => format!("(label {l} {})", s(b)),
        Stmt::ForIn {
            left,
            right,
            body,
            of,
            is_await,
        } => {
            let l = match left {
                ForLeft::Decl(k, p) => format!("({} {})", format!("{k:?}").to_lowercase(), pat(p)),
                ForLeft::Pattern(p) => pat(p),
            };
            let kw = match (*of, *is_await) {
                (true, true) => "for-await-of",
                (true, false) => "for-of",
                _ => "for-in",
            };
            format!("({kw} {l} {} {})", e(right), s(body))
        }
        Stmt::Throw(v) => format!("(throw {})", e(v)),
        Stmt::Try {
            block,
            param,
            handler,
            finalizer,
        } => {
            let b = |b: &Option<Vec<Stmt>>| {
                b.as_ref()
                    .map(|b| format!("(block{})", body(b)))
                    .unwrap_or_else(|| "-".into())
            };
            format!(
                "(try (block{}) {} {} {})",
                body(block),
                param.as_ref().map(pat).unwrap_or_else(|| "-".into()),
                b(handler),
                b(finalizer)
            )
        }
        Stmt::Switch(d, cases) => {
            let c: Vec<String> = cases
                .iter()
                .map(|(t, b)| match t {
                    Some(t) => format!("(case {}{})", e(t), body(b)),
                    None => format!("(default{})", body(b)),
                })
                .collect();
            format!("(switch {} {})", e(d), c.join(" "))
        }
        Stmt::Block(b) => format!("(block{})", body(b)),
        Stmt::Class(c) => class(c),
        Stmt::Empty => "(empty)".into(),
    }
}

pub fn sexpr(p: &Program) -> String {
    p.body.iter().map(s).collect::<Vec<_>>().join(" ")
}

// ---------- modules (ECMA-262 16.2) ----------

/// The hidden binding of an anonymous `export default` (not a valid identifier).
pub const DEFAULT_LOCAL: &str = "*default*";

#[derive(Debug, Clone, PartialEq)]
pub enum ImportName {
    /// `import * as ns`
    Namespace,
    /// A named import (`default` for default imports).
    Name(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImportEntry {
    pub module: String,
    pub import: ImportName,
    pub local: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ExportEntry {
    Local {
        export: String,
        local: String,
    },
    Indirect {
        export: String,
        module: String,
        import: String,
    },
    /// `export * from "m"`
    Star {
        module: String,
    },
    /// `export * as ns from "m"`
    StarAs {
        export: String,
        module: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Module {
    pub body: Vec<Stmt>,
    pub imports: Vec<ImportEntry>,
    pub exports: Vec<ExportEntry>,
    /// Requested module specifiers in source order, deduplicated.
    pub requests: Vec<String>,
}
