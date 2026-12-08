//! AST for the supported ECMAScript subset.
use crate::JsStr;
use std::rc::Rc;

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
}

#[derive(Debug, Clone, PartialEq)]
pub struct Prop {
    pub key: PropKey,
    pub value: Expr,
    pub kind: PropKind,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Function {
    pub name: Option<String>,
    pub params: Vec<(String, Option<Expr>)>,
    pub body: Vec<Stmt>,
    pub arrow: bool,
    pub strict: bool,
    /// Named function expressions bind their own name inside the body.
    pub binds_self: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Num(f64),
    Str(JsStr),
    /// quasis.len() == exprs.len() + 1
    Template(Vec<JsStr>, Vec<Expr>),
    Bool(bool),
    Null,
    Ident(String),
    This,
    Array(Vec<Option<Expr>>),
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
    New(Box<Expr>, Vec<Expr>),
    Member(Box<Expr>, String),
    Index(Box<Expr>, Box<Expr>),
    Seq(Vec<Expr>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stmt {
    Var(VarKind, Vec<(String, Option<Expr>)>),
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
    Return(Option<Expr>),
    Break,
    Continue,
    Throw(Expr),
    Try {
        block: Vec<Stmt>,
        param: Option<String>,
        handler: Option<Vec<Stmt>>,
        finalizer: Option<Vec<Stmt>>,
    },
    Switch(Expr, Vec<(Option<Expr>, Vec<Stmt>)>),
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
        Expr::Array(xs) => {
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
        Expr::Seq(xs) => format!("(seq {})", xs.iter().map(e).collect::<Vec<_>>().join(" ")),
    }
}

fn params(ps: &[(String, Option<Expr>)]) -> String {
    let p: Vec<String> = ps
        .iter()
        .map(|(n, d)| match d {
            Some(d) => format!("({n} {})", e(d)),
            None => n.clone(),
        })
        .collect();
    format!("({})", p.join(" "))
}

fn body(b: &[Stmt]) -> String {
    b.iter().map(|x| format!(" {}", s(x))).collect()
}

fn func(f: &Function) -> String {
    if f.arrow {
        format!("(arrow {}{})", params(&f.params), body(&f.body))
    } else {
        format!(
            "(function {} {}{})",
            f.name.as_deref().unwrap_or("-"),
            params(&f.params),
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
                    Some(i) => format!("({n} {})", e(i)),
                    None => format!("({n})"),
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
        Stmt::Break => "(break)".into(),
        Stmt::Continue => "(continue)".into(),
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
                param.as_deref().unwrap_or("-"),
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
        Stmt::Empty => "(empty)".into(),
    }
}

pub fn sexpr(p: &Program) -> String {
    p.body.iter().map(s).collect::<Vec<_>>().join(" ")
}
