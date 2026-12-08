//! Recursive-descent parser for the supported ECMAScript script subset (ECMA-262 sections 13-15).
use crate::ast::*;
use crate::lexer::{Lexer, Tok, Token};
use std::collections::HashSet;
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq)]
pub enum ParseError {
    SyntaxError(String, u32),
    Unsupported(&'static str),
    LimitExceeded(&'static str),
}

const MAX_DEPTH: usize = 256;

const RESERVED: &[&str] = &[
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "function",
    "if",
    "import",
    "in",
    "instanceof",
    "new",
    "null",
    "return",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "var",
    "void",
    "while",
    "with",
];

struct Scope {
    lexical: HashSet<String>,
    vars: HashSet<String>,
    function: bool,
}

pub struct Parser {
    lx: Lexer,
    cur: Token,
    prev_ends_expr: bool,
    depth: usize,
    in_function: bool,
    loops: usize,
    switches: usize,
    no_in: bool,
    scopes: Vec<Scope>,
}

type PResult<T> = Result<T, ParseError>;

fn describe(t: &Tok) -> String {
    match t {
        Tok::Ident(s) => format!("identifier {s}"),
        Tok::Num(_) => "number".into(),
        Tok::Str(_) => "string".into(),
        Tok::Template(..) => "template".into(),
        Tok::Punct(p) => p.to_string(),
        Tok::Eof => "end of input".into(),
    }
}

fn ends_expr(t: &Tok) -> bool {
    match t {
        Tok::Ident(s) => !matches!(
            s.as_str(),
            "return"
                | "typeof"
                | "instanceof"
                | "in"
                | "of"
                | "new"
                | "delete"
                | "void"
                | "throw"
                | "case"
                | "do"
                | "else"
                | "yield"
                | "await"
        ),
        Tok::Num(_) | Tok::Str(_) => true,
        Tok::Template(_, tail) => *tail,
        Tok::Punct(p) => matches!(*p, ")" | "]" | "}" | "++" | "--"),
        Tok::Eof => false,
    }
}

pub fn parse_script(src: &str) -> PResult<Program> {
    let mut lx = Lexer::new(src);
    let cur = lx.next(true)?;
    let mut p = Parser {
        lx,
        cur,
        prev_ends_expr: false,
        depth: 0,
        in_function: false,
        loops: 0,
        switches: 0,
        no_in: false,
        scopes: vec![Scope {
            lexical: HashSet::new(),
            vars: HashSet::new(),
            function: true,
        }],
    };
    let strict = p.directive_prologue();
    let mut body = vec![];
    while p.cur.tok != Tok::Eof {
        body.push(p.statement()?);
    }
    Ok(Program { body, strict })
}

impl Parser {
    fn err<T>(&self, m: impl Into<String>) -> PResult<T> {
        Err(ParseError::SyntaxError(m.into(), self.cur.line))
    }
    fn advance(&mut self) -> PResult<Token> {
        let regex_ok = !ends_expr(&self.cur.tok);
        let next = self.lx.next(regex_ok)?;
        self.prev_ends_expr = ends_expr(&self.cur.tok);
        Ok(std::mem::replace(&mut self.cur, next))
    }
    fn is(&self, p: &str) -> bool {
        matches!(&self.cur.tok, Tok::Punct(x) if *x == p)
    }
    fn is_kw(&self, k: &str) -> bool {
        matches!(&self.cur.tok, Tok::Ident(x) if x == k)
    }
    fn eat(&mut self, p: &str) -> PResult<bool> {
        if self.is(p) {
            self.advance()?;
            Ok(true)
        } else {
            Ok(false)
        }
    }
    fn expect(&mut self, p: &str) -> PResult<()> {
        if self.eat(p)? {
            Ok(())
        } else {
            self.err(format!(
                "expected {p} but found {}",
                describe(&self.cur.tok)
            ))
        }
    }
    fn semicolon(&mut self) -> PResult<()> {
        if self.eat(";")? || self.is("}") || self.cur.tok == Tok::Eof || self.cur.nl_before {
            return Ok(());
        }
        self.err(format!("expected ; but found {}", describe(&self.cur.tok)))
    }
    fn enter(&mut self) -> PResult<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(ParseError::LimitExceeded("nesting depth"));
        }
        Ok(())
    }
    fn leave(&mut self) {
        self.depth -= 1;
    }
    /// Peek at the token after `cur` without consuming anything.
    fn peek_next(&mut self) -> PResult<Tok> {
        let (i, line) = (self.lx.i, self.lx.line);
        let t = self.lx.next(false);
        self.lx.i = i;
        self.lx.line = line;
        Ok(t?.tok)
    }
    fn binding_ident(&mut self) -> PResult<String> {
        match &self.cur.tok {
            Tok::Ident(s) if !RESERVED.contains(&s.as_str()) => {
                let s = s.clone();
                self.advance()?;
                Ok(s)
            }
            Tok::Punct("{") | Tok::Punct("[") => {
                Err(ParseError::Unsupported("destructuring patterns"))
            }
            Tok::Punct("...") => Err(ParseError::Unsupported("spread/rest syntax")),
            t => self.err(format!("expected identifier but found {}", describe(t))),
        }
    }

    // ----- scopes / early errors -----
    fn push_scope(&mut self, function: bool) {
        self.scopes.push(Scope {
            lexical: HashSet::new(),
            vars: HashSet::new(),
            function,
        });
    }
    fn pop_scope(&mut self) {
        self.scopes.pop();
    }
    fn declare_lexical(&mut self, name: &str) -> PResult<()> {
        let s = self.scopes.last_mut().unwrap();
        if s.lexical.contains(name) || s.vars.contains(name) {
            return self.err(format!("redeclaration of {name}"));
        }
        s.lexical.insert(name.to_string());
        Ok(())
    }
    fn declare_var(&mut self, name: &str) -> PResult<()> {
        for i in (0..self.scopes.len()).rev() {
            if self.scopes[i].lexical.contains(name) {
                return self.err(format!("redeclaration of {name}"));
            }
            self.scopes[i].vars.insert(name.to_string());
            if self.scopes[i].function {
                break;
            }
        }
        Ok(())
    }

    fn directive_prologue(&mut self) -> bool {
        // Only detects a leading "use strict" string statement; it is still parsed normally.
        matches!(&self.cur.tok, Tok::Str(s) if *s == "use strict".encode_utf16().collect::<Vec<_>>())
    }

    // ----- statements -----
    fn block_body(&mut self) -> PResult<Vec<Stmt>> {
        self.expect("{")?;
        let mut out = vec![];
        while !self.is("}") {
            if self.cur.tok == Tok::Eof {
                return self.err("unexpected end of input");
            }
            out.push(self.statement()?);
        }
        self.advance()?;
        Ok(out)
    }

    fn statement(&mut self) -> PResult<Stmt> {
        self.enter()?;
        let r = self.statement_inner();
        self.leave();
        r
    }

    fn statement_inner(&mut self) -> PResult<Stmt> {
        if self.is("{") {
            self.push_scope(false);
            let b = self.block_body()?;
            self.pop_scope();
            return Ok(Stmt::Block(b));
        }
        if self.eat(";")? {
            return Ok(Stmt::Empty);
        }
        let Tok::Ident(kw) = self.cur.tok.clone() else {
            return self.expression_statement();
        };
        match kw.as_str() {
            "var" | "const" => {
                let s = self.var_decl()?;
                self.semicolon()?;
                Ok(s)
            }
            "let" => {
                let n = self.peek_next()?;
                if matches!(n, Tok::Ident(_) | Tok::Punct("[") | Tok::Punct("{")) {
                    let s = self.var_decl()?;
                    self.semicolon()?;
                    Ok(s)
                } else {
                    self.expression_statement()
                }
            }
            "function" => {
                let f = self.function(false)?;
                let name = f.name.clone().unwrap();
                if self.scopes.last().unwrap().function {
                    self.declare_var(&name)?;
                } else {
                    self.declare_lexical(&name)?;
                }
                Ok(Stmt::Function(f))
            }
            "async" if matches!(self.peek_next()?, Tok::Ident(ref f) if f == "function") => {
                Err(ParseError::Unsupported("async functions"))
            }
            "class" => Err(ParseError::Unsupported("class declarations")),
            "import" | "export" => Err(ParseError::Unsupported("modules (import/export)")),
            "with" => Err(ParseError::Unsupported("with statement")),
            "debugger" => {
                self.advance()?;
                self.semicolon()?;
                Ok(Stmt::Empty)
            }
            "if" => {
                self.advance()?;
                self.expect("(")?;
                let c = self.expression()?;
                self.expect(")")?;
                let t = self.statement()?;
                let f = if self.is_kw("else") {
                    self.advance()?;
                    Some(Box::new(self.statement()?))
                } else {
                    None
                };
                Ok(Stmt::If(c, Box::new(t), f))
            }
            "while" => {
                self.advance()?;
                self.expect("(")?;
                let c = self.expression()?;
                self.expect(")")?;
                self.loops += 1;
                let b = self.statement()?;
                self.loops -= 1;
                Ok(Stmt::While(c, Box::new(b)))
            }
            "do" => {
                self.advance()?;
                self.loops += 1;
                let b = self.statement()?;
                self.loops -= 1;
                if !self.is_kw("while") {
                    return self.err("expected while");
                }
                self.advance()?;
                self.expect("(")?;
                let c = self.expression()?;
                self.expect(")")?;
                // ASI special case: a semicolon after do-while is always optional.
                self.eat(";")?;
                Ok(Stmt::DoWhile(Box::new(b), c))
            }
            "for" => self.for_statement(),
            "return" => {
                if !self.in_function {
                    return self.err("return outside function");
                }
                self.advance()?;
                let v = if self.is(";")
                    || self.is("}")
                    || self.cur.tok == Tok::Eof
                    || self.cur.nl_before
                {
                    None
                } else {
                    Some(self.expression()?)
                };
                self.semicolon()?;
                Ok(Stmt::Return(v))
            }
            "break" | "continue" => {
                self.advance()?;
                if matches!(self.cur.tok, Tok::Ident(_)) && !self.cur.nl_before {
                    return Err(ParseError::Unsupported("labeled statements"));
                }
                if kw == "break" && self.loops == 0 && self.switches == 0 {
                    return self.err("break outside loop or switch");
                }
                if kw == "continue" && self.loops == 0 {
                    return self.err("continue outside loop");
                }
                self.semicolon()?;
                Ok(if kw == "break" {
                    Stmt::Break
                } else {
                    Stmt::Continue
                })
            }
            "throw" => {
                self.advance()?;
                if self.cur.nl_before {
                    return self.err("illegal newline after throw");
                }
                let v = self.expression()?;
                self.semicolon()?;
                Ok(Stmt::Throw(v))
            }
            "try" => {
                self.advance()?;
                self.push_scope(false);
                let block = self.block_body()?;
                self.pop_scope();
                let (mut param, mut handler, mut finalizer) = (None, None, None);
                if self.is_kw("catch") {
                    self.advance()?;
                    self.push_scope(false);
                    if self.eat("(")? {
                        let n = self.binding_ident()?;
                        self.declare_lexical(&n)?;
                        param = Some(n);
                        self.expect(")")?;
                    }
                    handler = Some(self.block_body()?);
                    self.pop_scope();
                }
                if self.is_kw("finally") {
                    self.advance()?;
                    self.push_scope(false);
                    finalizer = Some(self.block_body()?);
                    self.pop_scope();
                }
                if handler.is_none() && finalizer.is_none() {
                    return self.err("missing catch or finally after try");
                }
                Ok(Stmt::Try {
                    block,
                    param,
                    handler,
                    finalizer,
                })
            }
            "switch" => {
                self.advance()?;
                self.expect("(")?;
                let d = self.expression()?;
                self.expect(")")?;
                self.expect("{")?;
                self.push_scope(false);
                self.switches += 1;
                let mut cases = vec![];
                let mut seen_default = false;
                while !self.eat("}")? {
                    let test = if self.is_kw("case") {
                        self.advance()?;
                        Some(self.expression()?)
                    } else if self.is_kw("default") {
                        if seen_default {
                            return self.err("multiple default clauses");
                        }
                        seen_default = true;
                        self.advance()?;
                        None
                    } else {
                        return self.err(format!(
                            "expected case or default but found {}",
                            describe(&self.cur.tok)
                        ));
                    };
                    self.expect(":")?;
                    let mut body = vec![];
                    while !self.is("}") && !self.is_kw("case") && !self.is_kw("default") {
                        if self.cur.tok == Tok::Eof {
                            return self.err("unexpected end of input");
                        }
                        body.push(self.statement()?);
                    }
                    cases.push((test, body));
                }
                self.switches -= 1;
                self.pop_scope();
                Ok(Stmt::Switch(d, cases))
            }
            _ => {
                if matches!(self.peek_next()?, Tok::Punct(":")) && !RESERVED.contains(&kw.as_str())
                {
                    return Err(ParseError::Unsupported("labeled statements"));
                }
                self.expression_statement()
            }
        }
    }

    fn expression_statement(&mut self) -> PResult<Stmt> {
        let e = self.expression()?;
        self.semicolon()?;
        Ok(Stmt::Expr(e))
    }

    /// `var`/`let`/`const` declaration list (no trailing semicolon).
    fn var_decl(&mut self) -> PResult<Stmt> {
        let kind = match self.advance()?.tok {
            Tok::Ident(k) if k == "var" => VarKind::Var,
            Tok::Ident(k) if k == "let" => VarKind::Let,
            _ => VarKind::Const,
        };
        let mut decls = vec![];
        loop {
            let name = self.binding_ident()?;
            if kind != VarKind::Var && name == "let" {
                return self.err("let is disallowed as a lexically bound name");
            }
            match kind {
                VarKind::Var => self.declare_var(&name)?,
                _ => self.declare_lexical(&name)?,
            }
            let init = if self.eat("=")? {
                Some(self.assign()?)
            } else {
                None
            };
            let for_in_of = self.is_kw("in") || self.is_kw("of");
            if kind == VarKind::Const && init.is_none() && !for_in_of {
                return self.err("missing initializer in const declaration");
            }
            decls.push((name, init));
            if !self.eat(",")? {
                break;
            }
        }
        Ok(Stmt::Var(kind, decls))
    }

    fn for_statement(&mut self) -> PResult<Stmt> {
        self.advance()?;
        if self.is_kw("await") {
            return Err(ParseError::Unsupported("for await"));
        }
        self.expect("(")?;
        self.push_scope(false);
        let init = if self.is(";") {
            None
        } else {
            self.no_in = true;
            let s = if self.is_kw("var")
                || self.is_kw("const")
                || (self.is_kw("let")
                    && matches!(
                        self.peek_next()?,
                        Tok::Ident(_) | Tok::Punct("[") | Tok::Punct("{")
                    )) {
                self.var_decl()?
            } else {
                Stmt::Expr(self.expression()?)
            };
            self.no_in = false;
            Some(Box::new(s))
        };
        if self.is_kw("in") || self.is_kw("of") {
            return Err(ParseError::Unsupported("for-in/for-of loops"));
        }
        self.expect(";")?;
        let test = if self.is(";") {
            None
        } else {
            Some(self.expression()?)
        };
        self.expect(";")?;
        let update = if self.is(")") {
            None
        } else {
            Some(self.expression()?)
        };
        self.expect(")")?;
        self.loops += 1;
        let body = self.statement()?;
        self.loops -= 1;
        self.pop_scope();
        Ok(Stmt::For {
            init,
            test,
            update,
            body: Box::new(body),
        })
    }

    // ----- functions -----
    fn params(&mut self) -> PResult<Vec<(String, Option<Expr>)>> {
        self.expect("(")?;
        let mut ps = vec![];
        while !self.eat(")")? {
            let n = self.binding_ident()?;
            let d = if self.eat("=")? {
                Some(self.assign()?)
            } else {
                None
            };
            ps.push((n, d));
            if !self.is(")") {
                self.expect(",")?;
            }
        }
        Ok(ps)
    }

    fn function_body(&mut self, params: &[(String, Option<Expr>)]) -> PResult<(Vec<Stmt>, bool)> {
        let saved = (self.in_function, self.loops, self.switches, self.no_in);
        self.in_function = true;
        self.loops = 0;
        self.switches = 0;
        self.no_in = false;
        self.push_scope(true);
        for (p, _) in params {
            self.scopes.last_mut().unwrap().vars.insert(p.clone());
        }
        self.expect("{")?;
        let strict = self.directive_prologue();
        let mut out = vec![];
        while !self.is("}") {
            if self.cur.tok == Tok::Eof {
                return self.err("unexpected end of input");
            }
            out.push(self.statement()?);
        }
        self.advance()?;
        self.pop_scope();
        (self.in_function, self.loops, self.switches, self.no_in) = saved;
        Ok((out, strict))
    }

    /// `function` keyword is current. `expr` allows an anonymous function.
    fn function(&mut self, expr: bool) -> PResult<Rc<Function>> {
        self.advance()?;
        if self.is("*") {
            return Err(ParseError::Unsupported("generators"));
        }
        let name = if matches!(self.cur.tok, Tok::Ident(_)) {
            Some(self.binding_ident()?)
        } else if expr {
            None
        } else {
            return self.err("function declaration requires a name");
        };
        let binds_self = expr && name.is_some();
        self.method_rest(name, binds_self)
    }

    fn method_rest(&mut self, name: Option<String>, binds_self: bool) -> PResult<Rc<Function>> {
        let params = self.params()?;
        let (body, strict) = self.function_body(&params)?;
        Ok(Rc::new(Function {
            name,
            params,
            body,
            arrow: false,
            strict,
            binds_self,
        }))
    }

    fn arrow_ahead(&mut self) -> bool {
        // cur is "(": scan to the matching ")" and check for "=>".
        let (i, line) = (self.lx.i, self.lx.line);
        let mut depth = 1;
        let mut ok = false;
        while let Ok(t) = self.lx.next(false) {
            match t.tok {
                Tok::Punct("(") | Tok::Punct("[") | Tok::Punct("{") => depth += 1,
                Tok::Punct(")") | Tok::Punct("]") | Tok::Punct("}") => {
                    depth -= 1;
                    if depth == 0 {
                        ok = matches!(
                            self.lx.next(false),
                            Ok(Token {
                                tok: Tok::Punct("=>"),
                                nl_before: false,
                                ..
                            })
                        );
                        break;
                    }
                }
                Tok::Eof => break,
                _ => {}
            }
        }
        self.lx.i = i;
        self.lx.line = line;
        ok
    }

    fn arrow(&mut self, params: Vec<(String, Option<Expr>)>) -> PResult<Expr> {
        // cur is "=>"
        if self.cur.nl_before {
            return self.err("line terminator before =>");
        }
        self.advance()?;
        let (body, strict) = if self.is("{") {
            self.function_body(&params)?
        } else {
            let saved = (self.in_function, self.no_in);
            self.in_function = true;
            let e = self.assign()?;
            (self.in_function, self.no_in) = saved;
            (vec![Stmt::Return(Some(e))], false)
        };
        Ok(Expr::Function(Rc::new(Function {
            name: None,
            params,
            body,
            arrow: true,
            strict,
            binds_self: false,
        })))
    }

    // ----- expressions -----
    fn expression(&mut self) -> PResult<Expr> {
        let first = self.assign()?;
        if !self.is(",") {
            return Ok(first);
        }
        let mut xs = vec![first];
        while self.eat(",")? {
            xs.push(self.assign()?);
        }
        Ok(Expr::Seq(xs))
    }

    fn assign(&mut self) -> PResult<Expr> {
        self.enter()?;
        let r = self.assign_inner();
        self.leave();
        r
    }

    fn assign_inner(&mut self) -> PResult<Expr> {
        // Arrow functions.
        if let Tok::Ident(name) = self.cur.tok.clone() {
            if name == "async" && !self.cur.nl_before {
                // `async x =>`, `async (..) =>` and `async function` are unsupported; `async` alone is an identifier.
                let n = self.peek_next()?;
                if matches!(n, Tok::Punct("("))
                    || matches!(n, Tok::Ident(ref k) if !matches!(k.as_str(), "in" | "of" | "instanceof"))
                {
                    return Err(ParseError::Unsupported("async functions"));
                }
            }
            if !RESERVED.contains(&name.as_str()) && matches!(self.peek_next()?, Tok::Punct("=>")) {
                let n = self.binding_ident()?;
                return self.arrow(vec![(n, None)]);
            }
        }
        if self.is("(") && self.arrow_ahead() {
            let params = self.params()?;
            return self.arrow(params);
        }
        let lhs = self.conditional()?;
        let op = match &self.cur.tok {
            Tok::Punct(p)
                if matches!(
                    *p,
                    "=" | "+="
                        | "-="
                        | "*="
                        | "/="
                        | "%="
                        | "**="
                        | "<<="
                        | ">>="
                        | ">>>="
                        | "&="
                        | "|="
                        | "^="
                        | "&&="
                        | "||="
                        | "??="
                ) =>
            {
                *p
            }
            _ => return Ok(lhs),
        };
        match &lhs {
            Expr::Ident(_) | Expr::Member(..) | Expr::Index(..) => {}
            Expr::Object(_) | Expr::Array(_) if op == "=" => {
                return Err(ParseError::Unsupported("destructuring patterns"))
            }
            _ => return self.err("invalid assignment target"),
        }
        self.advance()?;
        let rhs = self.assign()?;
        Ok(Expr::Assign(op, Box::new(lhs), Box::new(rhs)))
    }

    fn conditional(&mut self) -> PResult<Expr> {
        let (c, _) = self.binary(1)?;
        if !self.is("?") {
            return Ok(c);
        }
        self.advance()?;
        let saved = self.no_in;
        self.no_in = false;
        let t = self.assign()?;
        self.no_in = saved;
        self.expect(":")?;
        let f = self.assign()?;
        Ok(Expr::Cond(Box::new(c), Box::new(t), Box::new(f)))
    }

    fn binop(&self) -> Option<(&'static str, u8)> {
        let p = match &self.cur.tok {
            Tok::Punct(p) => *p,
            Tok::Ident(k) if k == "instanceof" => "instanceof",
            Tok::Ident(k) if k == "in" && !self.no_in => "in",
            _ => return None,
        };
        let prec = match p {
            "??" => 1,
            "||" => 2,
            "&&" => 3,
            "|" => 4,
            "^" => 5,
            "&" => 6,
            "==" | "!=" | "===" | "!==" => 7,
            "<" | ">" | "<=" | ">=" | "instanceof" | "in" => 8,
            "<<" | ">>" | ">>>" => 9,
            "+" | "-" => 10,
            "*" | "/" | "%" => 11,
            "**" => 12,
            _ => return None,
        };
        Some((p, prec))
    }

    /// Precedence climbing. Returns the expression and the operator that formed it at this level
    /// (used to reject unparenthesized mixing of `??` with `||`/`&&`).
    fn binary(&mut self, min: u8) -> PResult<(Expr, Option<&'static str>)> {
        self.enter()?;
        let start_unary = matches!(&self.cur.tok, Tok::Punct("-" | "+" | "!" | "~"))
            || self.is_kw("typeof")
            || self.is_kw("void")
            || self.is_kw("delete");
        let mut left = self.unary()?;
        let mut tag: Option<&'static str> = None;
        while let Some((op, prec)) = self.binop() {
            if prec < min {
                break;
            }
            if op == "**" && start_unary && tag.is_none() {
                return self.err("unary operator before ** requires parentheses");
            }
            self.advance()?;
            let (right, rtag) = if op == "**" {
                self.binary(prec)?
            } else {
                self.binary(prec + 1)?
            };
            let logical = matches!(op, "&&" | "||" | "??");
            if logical {
                let bad = |t: Option<&str>| match op {
                    "??" => matches!(t, Some("||" | "&&")),
                    _ => t == Some("??"),
                };
                if bad(tag) || bad(rtag) {
                    return self.err("cannot mix ?? with || or && without parentheses");
                }
                left = Expr::Logical(op, Box::new(left), Box::new(right));
            } else {
                left = Expr::Binary(op, Box::new(left), Box::new(right));
            }
            tag = Some(op);
        }
        self.leave();
        Ok((left, tag))
    }

    fn unary(&mut self) -> PResult<Expr> {
        self.enter()?;
        let r = self.unary_inner();
        self.leave();
        r
    }

    fn unary_inner(&mut self) -> PResult<Expr> {
        let op = match &self.cur.tok {
            Tok::Punct(p @ ("!" | "-" | "+" | "~")) => Some(*p),
            Tok::Ident(k) if k == "typeof" => Some("typeof"),
            Tok::Ident(k) if k == "void" => Some("void"),
            Tok::Ident(k) if k == "delete" => Some("delete"),
            _ => None,
        };
        if let Some(op) = op {
            self.advance()?;
            let a = self.unary()?;
            return Ok(Expr::Unary(op, Box::new(a)));
        }
        if self.is("++") || self.is("--") {
            let op = if self.is("++") { "++" } else { "--" };
            self.advance()?;
            let t = self.unary()?;
            if !matches!(t, Expr::Ident(_) | Expr::Member(..) | Expr::Index(..)) {
                return self.err("invalid update target");
            }
            return Ok(Expr::Update {
                op,
                prefix: true,
                target: Box::new(t),
            });
        }
        let e = self.call_expr()?;
        if (self.is("++") || self.is("--")) && !self.cur.nl_before {
            let op = if self.is("++") { "++" } else { "--" };
            if !matches!(e, Expr::Ident(_) | Expr::Member(..) | Expr::Index(..)) {
                return self.err("invalid update target");
            }
            self.advance()?;
            return Ok(Expr::Update {
                op,
                prefix: false,
                target: Box::new(e),
            });
        }
        Ok(e)
    }

    fn args(&mut self) -> PResult<Vec<Expr>> {
        self.expect("(")?;
        let saved = self.no_in;
        self.no_in = false;
        let mut out = vec![];
        while !self.eat(")")? {
            if self.is("...") {
                return Err(ParseError::Unsupported("spread/rest syntax"));
            }
            out.push(self.assign()?);
            if !self.is(")") {
                self.expect(",")?;
            }
        }
        self.no_in = saved;
        Ok(out)
    }

    fn property_name_after_dot(&mut self) -> PResult<String> {
        match self.advance()?.tok {
            Tok::Ident(s) => Ok(s),
            Tok::Punct("#") => Err(ParseError::Unsupported("private names")),
            t => self.err(format!("expected property name but found {}", describe(&t))),
        }
    }

    fn member_tail(&mut self, mut e: Expr, calls: bool) -> PResult<Expr> {
        loop {
            if self.is(".") {
                self.advance()?;
                let n = self.property_name_after_dot()?;
                e = Expr::Member(Box::new(e), n);
            } else if self.is("[") {
                self.advance()?;
                let saved = self.no_in;
                self.no_in = false;
                let i = self.expression()?;
                self.no_in = saved;
                self.expect("]")?;
                e = Expr::Index(Box::new(e), Box::new(i));
            } else if calls && self.is("(") {
                let a = self.args()?;
                e = Expr::Call(Box::new(e), a);
            } else if self.is("?.") {
                return Err(ParseError::Unsupported("optional chaining"));
            } else if matches!(self.cur.tok, Tok::Template(..)) {
                return Err(ParseError::Unsupported("tagged templates"));
            } else {
                return Ok(e);
            }
        }
    }

    fn new_expr(&mut self) -> PResult<Expr> {
        if self.is_kw("new") {
            self.enter()?;
            self.advance()?;
            if self.is(".") {
                return Err(ParseError::Unsupported("new.target"));
            }
            let callee = self.new_expr()?;
            let args = if self.is("(") { self.args()? } else { vec![] };
            self.leave();
            return Ok(Expr::New(Box::new(callee), args));
        }
        let p = self.primary()?;
        self.member_tail(p, false)
    }

    fn call_expr(&mut self) -> PResult<Expr> {
        let e = self.new_expr()?;
        self.member_tail(e, true)
    }

    fn primary(&mut self) -> PResult<Expr> {
        let t = self.cur.tok.clone();
        match t {
            Tok::Num(n) => {
                self.advance()?;
                Ok(Expr::Num(n))
            }
            Tok::Str(s) => {
                self.advance()?;
                Ok(Expr::Str(s))
            }
            Tok::Template(s, tail) => self.template(s, tail),
            Tok::Punct("(") => {
                self.advance()?;
                let saved = self.no_in;
                self.no_in = false;
                let e = self.expression()?;
                self.no_in = saved;
                self.expect(")")?;
                Ok(e)
            }
            Tok::Punct("[") => {
                self.advance()?;
                let saved = self.no_in;
                self.no_in = false;
                let mut xs = vec![];
                loop {
                    if self.eat("]")? {
                        break;
                    }
                    if self.is(",") {
                        self.advance()?;
                        xs.push(None);
                        continue;
                    }
                    if self.is("...") {
                        return Err(ParseError::Unsupported("spread/rest syntax"));
                    }
                    xs.push(Some(self.assign()?));
                    if !self.is("]") {
                        self.expect(",")?;
                    }
                }
                self.no_in = saved;
                Ok(Expr::Array(xs))
            }
            Tok::Punct("{") => self.object(),
            Tok::Punct("/") | Tok::Punct("/=") => {
                Err(ParseError::Unsupported("regular expression literals"))
            }
            Tok::Ident(k) => match k.as_str() {
                "this" => {
                    self.advance()?;
                    Ok(Expr::This)
                }
                "null" => {
                    self.advance()?;
                    Ok(Expr::Null)
                }
                "true" | "false" => {
                    self.advance()?;
                    Ok(Expr::Bool(k == "true"))
                }
                "function" => Ok(Expr::Function(self.function(true)?)),
                "class" => Err(ParseError::Unsupported("class expressions")),
                "super" => Err(ParseError::Unsupported("super")),
                "import" => Err(ParseError::Unsupported("modules (import/export)")),
                _ if RESERVED.contains(&k.as_str()) => self.err(format!("unexpected keyword {k}")),
                _ => {
                    self.advance()?;
                    Ok(Expr::Ident(k))
                }
            },
            t => self.err(format!("unexpected {}", describe(&t))),
        }
    }

    fn template(&mut self, first: crate::JsStr, tail: bool) -> PResult<Expr> {
        let mut quasis = vec![first];
        let mut exprs = vec![];
        let mut done = tail;
        if done {
            self.advance()?;
            return Ok(Expr::Template(quasis, exprs));
        }
        self.advance()?;
        while !done {
            let saved = self.no_in;
            self.no_in = false;
            exprs.push(self.expression()?);
            self.no_in = saved;
            if !self.is("}") {
                return self.err("expected } in template");
            }
            let t = self.lx.template_continue()?;
            let Tok::Template(s, tail) = t.tok.clone() else {
                unreachable!()
            };
            quasis.push(s);
            done = tail;
            self.cur = t;
            self.advance()?;
        }
        Ok(Expr::Template(quasis, exprs))
    }

    fn object(&mut self) -> PResult<Expr> {
        self.advance()?;
        let saved = self.no_in;
        self.no_in = false;
        let mut props = vec![];
        while !self.eat("}")? {
            if self.is("...") {
                return Err(ParseError::Unsupported("spread/rest syntax"));
            }
            if self.is("*") {
                return Err(ParseError::Unsupported("generators"));
            }
            let mut t = self.advance()?;
            let mut kind = PropKind::Init;
            if let Tok::Ident(s) = &t.tok {
                let plain = matches!(
                    self.cur.tok,
                    Tok::Punct(",")
                        | Tok::Punct(":")
                        | Tok::Punct("(")
                        | Tok::Punct("}")
                        | Tok::Punct("=")
                );
                if (s == "get" || s == "set") && !plain {
                    kind = if s == "get" {
                        PropKind::Get
                    } else {
                        PropKind::Set
                    };
                    t = self.advance()?;
                } else if s == "async" && !plain {
                    return Err(ParseError::Unsupported("async functions"));
                }
            }
            let (key, ident) = match t.tok {
                Tok::Ident(s) => (PropKey::Named(s.encode_utf16().collect()), Some(s)),
                Tok::Str(s) => (PropKey::Named(s), None),
                Tok::Num(n) => (
                    PropKey::Named(crate::value::number_to_string(n).encode_utf16().collect()),
                    None,
                ),
                Tok::Punct("[") => {
                    let k = self.assign()?;
                    self.expect("]")?;
                    (PropKey::Computed(k), None)
                }
                t => return self.err(format!("unexpected {} in object literal", describe(&t))),
            };
            let method_name = match &key {
                PropKey::Named(k) => Some(String::from_utf16_lossy(k)),
                _ => None,
            };
            let value = if kind != PropKind::Init {
                let f = self.method_rest(method_name, false)?;
                let n = f.params.len();
                if kind == PropKind::Get && n != 0 {
                    return self.err("getter must have no parameters");
                }
                if kind == PropKind::Set && n != 1 {
                    return self.err("setter must have exactly one parameter");
                }
                Expr::Function(f)
            } else if self.eat(":")? {
                self.assign()?
            } else if self.is("(") {
                Expr::Function(self.method_rest(method_name, false)?)
            } else if let Some(id) = ident.filter(|i| !RESERVED.contains(&i.as_str())) {
                if self.is("=") {
                    return Err(ParseError::Unsupported("destructuring patterns"));
                }
                Expr::Ident(id)
            } else {
                return self.err(format!("expected : but found {}", describe(&self.cur.tok)));
            };
            props.push(Prop { key, value, kind });
            if !self.is("}") {
                self.expect(",")?;
            }
        }
        self.no_in = saved;
        Ok(Expr::Object(props))
    }
}
