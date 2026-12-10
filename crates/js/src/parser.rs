//! Recursive-descent parser for the supported ECMAScript script subset (ECMA-262 sections 13-15).
use crate::ast::*;
use crate::lexer::{Lexer, Tok, Token};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq)]
pub enum ParseError {
    SyntaxError(String, u32),
    Unsupported(&'static str),
    LimitExceeded(&'static str),
}

const MAX_DEPTH: usize = 1024;
/// Native stack the recursive-descent parser may use before reporting LimitExceeded. The
/// depth counter alone is not enough: frame sizes differ between debug and release builds.
/// Sized for the 256 MiB renderer/test262 threads: deeply nested real-world bundles
/// (minified React) need several MiB in debug builds; the depth counter above is the
/// hard cap, this is the stack-exhaustion backstop. Threads that parse with the
/// default 8 MiB stack (JS shell) still trip this well before overflowing in release
/// (frames are smaller), and the depth cap bounds debug frames too.
/// Per-thread stack budget. The renderer and test262 runner spawn 256 MiB
/// threads; the JS shell and unit tests run on default 8 MiB stacks. A fixed
/// byte budget cannot serve both (on an 8 MiB stack, a 64 MiB budget lets the
/// native stack overflow first — abort, not a clean LimitExceeded). Approximate
/// the current thread's stack size from the stack pointer's alignment: Linux
/// main/test threads map ~8 MiB from a high address; explicitly sized threads
/// sit far lower. We cannot read the exact limit portably, so use the depth
/// counter as the primary bound and this budget as a backstop sized to the
/// smaller stacks: at ~10 KiB per nesting level (debug), 512 levels ≈ 5 MiB,
/// safely inside 8 MiB; big-stack threads stop at MAX_DEPTH instead.
const MAX_STACK_BYTES: usize = 1024 * 1024;

fn stack_addr() -> usize {
    let probe = 0u8;
    std::hint::black_box(&probe) as *const u8 as usize
}

/// ReservedWord (12.7.1) plus the literals, as spelled (used by the lexer for escaped names).
pub(crate) fn is_reserved_word(s: &str) -> bool {
    RESERVED.contains(&s)
}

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
    /// Lexer state before `cur` was scanned, and whether the token before `cur` was `}`:
    /// lets a `/` after a block-like statement be rescanned as a regular expression.
    cur_start: (usize, u32),
    prev_close_brace: bool,
    depth: usize,
    in_function: bool,
    loops: usize,
    switches: usize,
    no_in: bool,
    scopes: Vec<Scope>,
    /// Enclosing labels in the current function: (name, labels an iteration statement).
    labels: Vec<(String, bool)>,
    /// Outstanding CoverInitializedName occurrences not yet reinterpreted as patterns.
    cover_inits: usize,
    /// Set while parsing an element of an array/object literal (which may become a pattern).
    allow_cover: bool,
    /// Current code is strict mode code.
    strict: bool,
    /// Inside a generator function body (`yield` is an operator).
    in_generator: bool,
    /// Inside an async function body (`await` is an operator).
    in_async: bool,
    /// Module goal (import.meta allowed).
    module: bool,
    /// Inside a method body (super property access allowed); arrows inherit it.
    in_method: bool,
    /// Primary expression already parsed by lookahead (`async` that was not an arrow).
    injected_primary: Option<Expr>,
    /// `super(...)` allowed (derived class constructors and arrows inside them).
    allow_super_call: bool,
    /// `new.target` allowed (inside non-arrow functions, field initializers, static blocks).
    new_target_ok: bool,
    /// Inside a class field initializer or static block (`arguments` is an early error).
    in_field_init: bool,
    /// Inside a class static block (`await` is reserved).
    in_static_block: bool,
    /// One-shot: the next function_rest parses a derived class constructor.
    ctor_super: bool,
    /// Approximate native stack address at parse start (stacks grow downward).
    stack_base: usize,
    /// Private names declared by each enclosing class body, and unresolved references.
    private_scopes: Vec<PrivateScope>,
}

type PResult<T> = Result<T, ParseError>;
/// Private names declared by a class body and the (name, line) references seen inside it.
type PrivateScope = (HashSet<String>, Vec<(String, u32)>);
type Params = (Vec<(Pattern, Option<Expr>)>, Option<Pattern>);

fn describe(t: &Tok) -> String {
    match t {
        Tok::Ident(s) => format!("identifier {s}"),
        Tok::Num(_) | Tok::Big(_) => "number".into(),
        Tok::Str(_) => "string".into(),
        Tok::Template(..) => "template".into(),
        Tok::Punct(p) => p.to_string(),
        Tok::Private(n) => format!("#{n}"),
        Tok::Regex(..) => "regular expression".into(),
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
        Tok::Num(_) | Tok::Big(_) | Tok::Str(_) | Tok::Private(_) | Tok::Regex(..) => true,
        Tok::Template(_, _, tail) => *tail,
        Tok::Punct(p) => matches!(*p, ")" | "]" | "}" | "++" | "--"),
        Tok::Eof => false,
    }
}

pub fn parse_script(src: &str) -> PResult<Program> {
    parse_with(src, &ParseOptions::default())
}

/// Context for parsing eval code (PerformEval 19.2.1.1 steps 5-11).
#[derive(Debug, Clone, Default)]
pub struct ParseOptions {
    pub strict: bool,
    pub new_target_ok: bool,
    pub in_method: bool,
    pub allow_super_call: bool,
    pub in_field_init: bool,
    /// Names of private identifiers visible at the call site (direct eval in class bodies).
    pub private_names: Vec<String>,
}

/// Parse module code (ECMA-262 16.2): strict, top-level `await`, import/export declarations.
pub fn parse_module(src: &str) -> PResult<Module> {
    let mut lx = Lexer::new(src);
    let cur = lx.next(true)?;
    let mut p = Parser {
        lx,
        cur,
        prev_ends_expr: false,
        cur_start: (0, 1),
        prev_close_brace: false,
        depth: 0,
        in_function: false,
        loops: 0,
        switches: 0,
        no_in: false,
        labels: vec![],
        cover_inits: 0,
        allow_cover: false,
        strict: true,
        in_generator: false,
        in_async: true,
        module: true,
        in_method: false,
        injected_primary: None,
        allow_super_call: false,
        new_target_ok: false,
        in_field_init: false,
        in_static_block: false,
        private_scopes: vec![],
        ctor_super: false,
        stack_base: stack_addr(),
        scopes: vec![Scope {
            lexical: HashSet::new(),
            vars: HashSet::new(),
            function: true,
        }],
    };
    let mut m = Module {
        body: vec![],
        imports: vec![],
        exports: vec![],
        requests: vec![],
    };
    while p.cur.tok != Tok::Eof {
        let kw = match &p.cur.tok {
            Tok::Ident(k) if !p.cur.escaped => Some(k.clone()),
            _ => None,
        };
        match kw.as_deref() {
            Some("import") if !matches!(p.peek_next()?, Tok::Punct("(") | Tok::Punct(".")) => {
                p.import_decl(&mut m)?;
            }
            Some("export") => p.export_decl(&mut m)?,
            _ => {
                let s = p.statement()?;
                m.body.push(s);
            }
        }
    }
    if let Some((_, refs)) = p.private_scopes.pop() {
        if let Some((n, line)) = refs.into_iter().next() {
            return Err(ParseError::SyntaxError(
                format!("reference to undeclared private name #{n}"),
                line,
            ));
        }
    }
    // Early errors (16.2.1.1): duplicate exported names; duplicate import bindings; exported
    // local names must be declared.
    let mut seen = HashSet::new();
    for e in &m.exports {
        let name = match e {
            ExportEntry::Local { export, .. }
            | ExportEntry::Indirect { export, .. }
            | ExportEntry::StarAs { export, .. } => Some(export),
            ExportEntry::Star { .. } => None,
        };
        if let Some(n) = name {
            if !seen.insert(n.clone()) {
                return p.err(format!("Duplicate export of '{n}'"));
            }
        }
    }
    let mut locals = HashSet::new();
    for i in &m.imports {
        if !locals.insert(i.local.clone())
            || p.scopes[0].lexical.contains(&i.local)
            || p.scopes[0].vars.contains(&i.local)
        {
            return p.err(format!(
                "Identifier '{}' has already been declared",
                i.local
            ));
        }
    }
    let declared = |n: &str| {
        n == DEFAULT_LOCAL
            || p.scopes[0].lexical.contains(n)
            || p.scopes[0].vars.contains(n)
            || locals.contains(n)
    };
    for e in &m.exports {
        if let ExportEntry::Local { local, .. } = e {
            if !declared(local) {
                return p.err(format!("Export '{local}' is not defined in module"));
            }
        }
    }
    Ok(m)
}

impl Parser {
    fn module_specifier(&mut self) -> PResult<String> {
        match self.cur.tok.clone() {
            Tok::Str(s) => {
                self.advance()?;
                Ok(String::from_utf16_lossy(&s))
            }
            _ => self.err("module specifier must be a string"),
        }
    }

    /// `with { type: "json" }` import attributes: unsupported (explicit).
    fn import_attributes(&mut self) -> PResult<()> {
        if self.is_kw("with") || (self.is_kw("assert") && !self.cur.nl_before) {
            return Err(ParseError::Unsupported("import attributes (JSON modules)"));
        }
        Ok(())
    }

    /// ModuleExportName: IdentifierName or a well-formed string literal.
    fn export_name(&mut self) -> PResult<(String, bool)> {
        match self.cur.tok.clone() {
            Tok::Str(s) => {
                let r = String::from_utf16(&s).map_err(|_| {
                    ParseError::SyntaxError(
                        "export name is not well-formed Unicode".into(),
                        self.cur.line,
                    )
                })?;
                self.advance()?;
                Ok((r, true))
            }
            Tok::Ident(n) => {
                self.advance()?;
                Ok((n, false))
            }
            _ => self.err("expected an export name"),
        }
    }

    fn add_request(m: &mut Module, spec: &str) {
        if !m.requests.iter().any(|r| r == spec) {
            m.requests.push(spec.to_string());
        }
    }

    fn import_binding(&mut self) -> PResult<String> {
        let n = self.binding_ident()?;
        Ok(n)
    }

    fn import_decl(&mut self, m: &mut Module) -> PResult<()> {
        self.advance()?; // import
        if let Tok::Str(_) = self.cur.tok {
            let spec = self.module_specifier()?;
            self.import_attributes()?;
            Self::add_request(m, &spec);
            self.semicolon()?;
            return Ok(());
        }
        let mut entries: Vec<(ImportName, String)> = vec![];
        let mut need_more = true;
        if matches!(self.cur.tok, Tok::Ident(_)) && !self.is("{") && !self.is("*") {
            let local = self.import_binding()?;
            entries.push((ImportName::Name("default".into()), local));
            need_more = self.eat(",")?;
        }
        if need_more {
            if self.eat("*")? {
                if !self.is_kw("as") {
                    return self.err("expected 'as'");
                }
                self.advance()?;
                let local = self.import_binding()?;
                entries.push((ImportName::Namespace, local));
            } else if self.eat("{")? {
                while !self.is("}") {
                    let (name, is_str) = self.export_name()?;
                    let local = if self.is_kw("as") {
                        self.advance()?;
                        self.import_binding()?
                    } else {
                        if is_str || RESERVED.contains(&name.as_str()) {
                            return self.err("string import names need 'as'");
                        }
                        self.check_binding_name(&name)?;
                        name.clone()
                    };
                    entries.push((ImportName::Name(name), local));
                    if !self.eat(",")? {
                        break;
                    }
                }
                self.expect("}")?;
            } else {
                return self.err("invalid import declaration");
            }
        }
        if !self.is_kw("from") {
            return self.err("expected 'from'");
        }
        self.advance()?;
        let spec = self.module_specifier()?;
        self.import_attributes()?;
        self.semicolon()?;
        Self::add_request(m, &spec);
        for (import, local) in entries {
            m.imports.push(ImportEntry {
                module: spec.clone(),
                import,
                local,
            });
        }
        Ok(())
    }

    fn export_decl(&mut self, m: &mut Module) -> PResult<()> {
        self.advance()?; // export
        if self.eat("*")? {
            let alias = if self.is_kw("as") {
                self.advance()?;
                Some(self.export_name()?.0)
            } else {
                None
            };
            if !self.is_kw("from") {
                return self.err("expected 'from'");
            }
            self.advance()?;
            let spec = self.module_specifier()?;
            self.import_attributes()?;
            self.semicolon()?;
            Self::add_request(m, &spec);
            m.exports.push(match alias {
                Some(export) => ExportEntry::StarAs {
                    export,
                    module: spec,
                },
                None => ExportEntry::Star { module: spec },
            });
            return Ok(());
        }
        if self.eat("{")? {
            let mut names: Vec<(String, bool, String)> = vec![];
            while !self.is("}") {
                let (local, is_str) = self.export_name()?;
                let export = if self.is_kw("as") {
                    self.advance()?;
                    self.export_name()?.0
                } else {
                    local.clone()
                };
                names.push((local, is_str, export));
                if !self.eat(",")? {
                    break;
                }
            }
            self.expect("}")?;
            if self.is_kw("from") {
                self.advance()?;
                let spec = self.module_specifier()?;
                self.import_attributes()?;
                self.semicolon()?;
                Self::add_request(m, &spec);
                for (import, _, export) in names {
                    m.exports.push(ExportEntry::Indirect {
                        export,
                        module: spec.clone(),
                        import,
                    });
                }
            } else {
                self.semicolon()?;
                for (local, is_str, export) in names {
                    if is_str || RESERVED.contains(&local.as_str()) {
                        return self.err(format!("'{local}' cannot be exported without 'from'"));
                    }
                    m.exports.push(ExportEntry::Local { export, local });
                }
            }
            return Ok(());
        }
        if self.is_kw("default") {
            self.advance()?;
            let async_fn = self.is_kw("async")
                && matches!(self.peek_token()?, Token { tok: Tok::Ident(ref f), nl_before: false, .. } if f == "function");
            if self.is_kw("function") || async_fn {
                if async_fn {
                    self.advance()?;
                }
                let f = self.function_kind(true, async_fn)?;
                // A declaration: its name is a module binding, not a self-binding.
                let mut d = (*f).clone();
                d.binds_self = false;
                let f = Rc::new(d);
                match f.name.clone() {
                    Some(n) => {
                        self.declare_var(&n)?;
                        m.body.push(Stmt::Function(f));
                        m.exports.push(ExportEntry::Local {
                            export: "default".into(),
                            local: n,
                        });
                    }
                    None => {
                        let mut g = (*f).clone();
                        g.name = Some(DEFAULT_LOCAL.into());
                        m.body.push(Stmt::Function(Rc::new(g)));
                        m.exports.push(ExportEntry::Local {
                            export: "default".into(),
                            local: DEFAULT_LOCAL.into(),
                        });
                    }
                }
                return Ok(());
            }
            if self.is_kw("class") {
                let c = self.class(true)?;
                match c.name.clone() {
                    Some(n) => {
                        self.declare_lexical(&n)?;
                        m.body.push(Stmt::Class(c));
                        m.exports.push(ExportEntry::Local {
                            export: "default".into(),
                            local: n,
                        });
                    }
                    None => {
                        m.body.push(Stmt::Var(
                            VarKind::Const,
                            vec![(Pattern::Ident(DEFAULT_LOCAL.into()), Some(Expr::Class(c)))],
                        ));
                        m.exports.push(ExportEntry::Local {
                            export: "default".into(),
                            local: DEFAULT_LOCAL.into(),
                        });
                    }
                }
                return Ok(());
            }
            let e = self.assign()?;
            self.semicolon()?;
            m.body.push(Stmt::Var(
                VarKind::Const,
                vec![(Pattern::Ident(DEFAULT_LOCAL.into()), Some(e))],
            ));
            m.exports.push(ExportEntry::Local {
                export: "default".into(),
                local: DEFAULT_LOCAL.into(),
            });
            return Ok(());
        }
        // export Declaration / VariableStatement
        let s = self.statement()?;
        let names: Vec<String> = match &s {
            Stmt::Var(_, ds) => ds.iter().flat_map(|(p, _)| p.bound_names()).collect(),
            Stmt::Function(f) => f.name.clone().into_iter().collect(),
            Stmt::Class(c) => c.name.clone().into_iter().collect(),
            _ => return self.err("invalid export declaration"),
        };
        for n in names {
            m.exports.push(ExportEntry::Local {
                export: n.clone(),
                local: n,
            });
        }
        m.body.push(s);
        Ok(())
    }
}

pub fn parse_with(src: &str, opts: &ParseOptions) -> PResult<Program> {
    let mut lx = Lexer::new(src);
    let cur = lx.next(true)?;
    let mut p = Parser {
        lx,
        cur,
        prev_ends_expr: false,
        cur_start: (0, 1),
        prev_close_brace: false,
        depth: 0,
        in_function: false,
        loops: 0,
        switches: 0,
        no_in: false,
        labels: vec![],
        cover_inits: 0,
        allow_cover: false,
        strict: false,
        in_generator: false,
        in_async: false,
        module: false,
        in_method: opts.in_method,
        injected_primary: None,
        allow_super_call: opts.allow_super_call,
        new_target_ok: opts.new_target_ok,
        in_field_init: opts.in_field_init,
        in_static_block: false,
        private_scopes: if opts.private_names.is_empty() {
            vec![]
        } else {
            vec![(opts.private_names.iter().cloned().collect(), vec![])]
        },
        ctor_super: false,
        stack_base: stack_addr(),
        scopes: vec![Scope {
            lexical: HashSet::new(),
            vars: HashSet::new(),
            function: true,
        }],
    };
    let strict = p.directive_prologue() || opts.strict;
    p.strict = strict;
    let mut body = vec![];
    while p.cur.tok != Tok::Eof {
        body.push(p.statement()?);
    }
    if let Some((_, refs)) = p.private_scopes.pop() {
        if let Some((n, line)) = refs
            .into_iter()
            .find(|(n, _)| !opts.private_names.contains(n))
        {
            return Err(ParseError::SyntaxError(
                format!("reference to undeclared private name #{n}"),
                line,
            ));
        }
    }
    Ok(Program { body, strict })
}

impl Parser {
    fn err<T>(&self, m: impl Into<String>) -> PResult<T> {
        Err(ParseError::SyntaxError(m.into(), self.cur.line))
    }
    fn advance(&mut self) -> PResult<Token> {
        let regex_ok = !ends_expr(&self.cur.tok);
        let start = (self.lx.i, self.lx.line);
        let next = self.lx.next(regex_ok)?;
        self.cur_start = start;
        self.prev_close_brace = matches!(self.cur.tok, Tok::Punct("}"));
        self.prev_ends_expr = ends_expr(&self.cur.tok);
        Ok(std::mem::replace(&mut self.cur, next))
    }
    fn is(&self, p: &str) -> bool {
        matches!(&self.cur.tok, Tok::Punct(x) if *x == p)
    }
    fn is_kw(&self, k: &str) -> bool {
        !self.cur.escaped && matches!(&self.cur.tok, Tok::Ident(x) if x == k)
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
        let used = self.stack_base.saturating_sub(stack_addr());
        if self.depth > MAX_DEPTH || used > MAX_STACK_BYTES {
            return Err(ParseError::LimitExceeded("nesting depth"));
        }
        Ok(())
    }
    fn leave(&mut self) {
        self.depth -= 1;
    }
    /// Peek at the full token after `cur` (with its line-terminator flag).
    fn peek_token(&mut self) -> PResult<Token> {
        let (i, line) = (self.lx.i, self.lx.line);
        let t = self.lx.next(false);
        self.lx.i = i;
        self.lx.line = line;
        t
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
                self.check_binding_name(&s)?;
                self.advance()?;
                Ok(s)
            }
            t => self.err(format!("expected identifier but found {}", describe(t))),
        }
    }

    /// Early errors for BindingIdentifier / IdentifierReference names (13.1.1).
    fn check_binding_name(&self, s: &str) -> PResult<()> {
        if s.starts_with(crate::lexer::ESCAPED_RESERVED) {
            return self.err("keywords cannot contain escape sequences");
        }
        if (self.in_async || self.in_static_block) && s == "await" {
            return self.err("'await' is not a valid identifier in async functions");
        }
        if self.in_generator && s == "yield" {
            return self.err("'yield' is not a valid identifier in generators");
        }
        if self.strict
            && matches!(
                s,
                "yield"
                    | "let"
                    | "static"
                    | "implements"
                    | "interface"
                    | "package"
                    | "private"
                    | "protected"
                    | "public"
                    | "eval"
                    | "arguments"
            )
        {
            return self.err(format!(
                "'{s}' may not be used as a binding name in strict mode"
            ));
        }
        Ok(())
    }

    /// BindingIdentifier or BindingPattern (14.3.3).
    fn binding_pattern(&mut self) -> PResult<Pattern> {
        self.enter()?;
        let r = self.binding_pattern_inner();
        self.leave();
        r
    }

    fn binding_pattern_inner(&mut self) -> PResult<Pattern> {
        if self.eat("[")? {
            let mut elems = vec![];
            let mut rest = None;
            loop {
                if self.eat("]")? {
                    break;
                }
                if self.eat(",")? {
                    elems.push(None);
                    continue;
                }
                if self.eat("...")? {
                    rest = Some(Box::new(self.binding_pattern()?));
                    self.expect("]")?;
                    break;
                }
                elems.push(Some(self.binding_element()?));
                if !self.is("]") {
                    self.expect(",")?;
                }
            }
            return Ok(Pattern::Array { elems, rest });
        }
        if self.eat("{")? {
            let mut props = vec![];
            let mut rest = None;
            while !self.eat("}")? {
                if self.eat("...")? {
                    rest = Some(Box::new(Pattern::Ident(self.binding_ident()?)));
                    self.expect("}")?;
                    break;
                }
                let t = self.advance()?;
                let (key, ident) = self.property_key(t)?;
                if self.eat(":")? {
                    let (p, d) = self.binding_element()?;
                    props.push((key, p, d));
                } else {
                    let Some(id) = ident.filter(|i| !RESERVED.contains(&i.as_str())) else {
                        return self.err("expected : in object binding pattern");
                    };
                    let d = if self.eat("=")? {
                        Some(self.assign()?)
                    } else {
                        None
                    };
                    props.push((key, Pattern::Ident(id), d));
                }
                if !self.is("}") {
                    self.expect(",")?;
                }
            }
            return Ok(Pattern::Object { props, rest });
        }
        Ok(Pattern::Ident(self.binding_ident()?))
    }

    fn binding_element(&mut self) -> PResult<(Pattern, Option<Expr>)> {
        let p = self.binding_pattern()?;
        let d = if self.eat("=")? {
            Some(self.assign()?)
        } else {
            None
        };
        Ok((p, d))
    }

    /// PropertyName after its first token has been consumed: (key, identifier spelling).
    fn property_key(&mut self, t: Token) -> PResult<(PropKey, Option<String>)> {
        Ok(match t.tok {
            Tok::Ident(s) => (PropKey::Named(s.encode_utf16().collect()), Some(s)),
            Tok::Str(s) => (PropKey::Named(s), None),
            Tok::Num(n) => (
                PropKey::Named(crate::value::number_to_string(n).encode_utf16().collect()),
                None,
            ),
            Tok::Big(b) => (
                PropKey::Named(b.to_string_radix(10).encode_utf16().collect()),
                None,
            ),
            Tok::Punct("[") => {
                let saved = std::mem::replace(&mut self.no_in, false);
                let k = self.assign()?;
                self.no_in = saved;
                self.expect("]")?;
                (PropKey::Computed(k), None)
            }
            t => return self.err(format!("unexpected {} as property name", describe(&t))),
        })
    }

    /// Reinterpret an expression as an assignment pattern (13.15.5 cover grammar).
    fn reinterpret_pattern(&mut self, e: Expr) -> PResult<Pattern> {
        match e {
            Expr::Ident(n) => Ok(Pattern::Ident(n)),
            Expr::Member(..)
            | Expr::Index(..)
            | Expr::PrivateMember(..)
            | Expr::SuperMember(_)
            | Expr::SuperIndex(_) => Ok(Pattern::Target(Box::new(e))),
            Expr::Array(xs, spread_comma) => {
                if spread_comma {
                    return self.err("rest element may not have a trailing comma");
                }
                let n = xs.len();
                let mut elems = vec![];
                let mut rest = None;
                for (i, x) in xs.into_iter().enumerate() {
                    match x {
                        None => elems.push(None),
                        Some(Expr::Spread(t)) => {
                            if i + 1 != n {
                                return self.err("rest element must be last");
                            }
                            if matches!(*t, Expr::Assign(..) | Expr::AssignPattern(..)) {
                                return self.err("rest element may not have a default");
                            }
                            rest = Some(Box::new(self.reinterpret_pattern(*t)?));
                        }
                        Some(x) => elems.push(Some(self.reinterpret_element(x)?)),
                    }
                }
                Ok(Pattern::Array { elems, rest })
            }
            Expr::Object(ps) => {
                let n = ps.len();
                let mut props = vec![];
                let mut rest = None;
                for (i, p) in ps.into_iter().enumerate() {
                    match p.kind {
                        PropKind::Init => {
                            if p.method {
                                return self.err("invalid destructuring target");
                            }
                            match p.value {
                                Expr::CoverInit(name, d) => {
                                    self.cover_inits -= 1;
                                    props.push((p.key, Pattern::Ident(name), Some(*d)));
                                }
                                v => {
                                    let (pt, d) = self.reinterpret_element(v)?;
                                    props.push((p.key, pt, d));
                                }
                            }
                        }
                        PropKind::Spread => {
                            if i + 1 != n {
                                return self.err("rest element must be last");
                            }
                            if !matches!(
                                p.value,
                                Expr::Ident(_)
                                    | Expr::Member(..)
                                    | Expr::Index(..)
                                    | Expr::PrivateMember(..)
                                    | Expr::SuperMember(_)
                                    | Expr::SuperIndex(_)
                            ) {
                                return self.err("invalid rest element");
                            }
                            rest = Some(Box::new(self.reinterpret_pattern(p.value)?));
                        }
                        _ => return self.err("invalid destructuring target"),
                    }
                }
                Ok(Pattern::Object { props, rest })
            }
            _ => self.err("invalid destructuring assignment target"),
        }
    }

    fn reinterpret_element(&mut self, e: Expr) -> PResult<(Pattern, Option<Expr>)> {
        match e {
            Expr::Assign("=", t, d) => Ok((self.reinterpret_pattern(*t)?, Some(*d))),
            Expr::AssignPattern(p, d) => Ok((*p, Some(*d))),
            e => Ok((self.reinterpret_pattern(e)?, None)),
        }
    }

    /// True when the tokens ahead form `ident :`* followed by an iteration statement.
    fn label_is_loop(&mut self) -> bool {
        let (i, line) = (self.lx.i, self.lx.line);
        // cur is the label identifier; the lexer is positioned after it.
        let mut ok = false;
        while let Ok(Tok::Punct(":")) = self.lx.next(false).map(|t| t.tok) {
            match self.lx.next(false).map(|t| t.tok) {
                Ok(Tok::Ident(k)) if matches!(k.as_str(), "for" | "while" | "do") => {
                    ok = true;
                    break;
                }
                Ok(Tok::Ident(_)) => continue,
                _ => break,
            }
        }
        self.lx.i = i;
        self.lx.line = line;
        ok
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

    /// Directive prologue (11.2.1): leading string-literal statements; true if one of them is
    /// "use strict". The statements are still parsed normally afterwards.
    fn directive_prologue(&mut self) -> bool {
        let use_strict: Vec<u16> = "use strict".encode_utf16().collect();
        let (i, line) = (self.lx.i, self.lx.line);
        let mut tok = self.cur.tok.clone();
        let mut found = false;
        while let Tok::Str(s) = &tok {
            if *s == use_strict {
                found = true;
            }
            match self.lx.next(false) {
                Ok(t) => match t.tok {
                    Tok::Punct(";") => match self.lx.next(false) {
                        Ok(n) => tok = n.tok,
                        Err(_) => break,
                    },
                    Tok::Punct("}") | Tok::Eof => break,
                    ref n if t.nl_before && matches!(n, Tok::Str(_)) => tok = t.tok,
                    _ => break,
                },
                Err(_) => break,
            }
        }
        self.lx.i = i;
        self.lx.line = line;
        found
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
        let s = r?;
        // After a statement ending in `}` that is not an expression (block, declaration,
        // compound statement), a `/` begins a regular expression literal, not a division.
        if self.prev_close_brace
            && matches!(
                s,
                Stmt::Block(_)
                    | Stmt::Function(_)
                    | Stmt::Class(_)
                    | Stmt::If { .. }
                    | Stmt::While { .. }
                    | Stmt::For { .. }
                    | Stmt::ForIn { .. }
                    | Stmt::Labeled { .. }
                    | Stmt::Try { .. }
                    | Stmt::Switch { .. }
            )
            && matches!(self.cur.tok, Tok::Punct("/") | Tok::Punct("/="))
        {
            (self.lx.i, self.lx.line) = self.cur_start;
            self.cur = self.lx.next(true)?;
        }
        Ok(s)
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
        if self.cur.escaped && !matches!(self.peek_next()?, Tok::Punct(":")) {
            return self.expression_statement();
        }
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
            "async" if matches!(self.peek_token()?, Token { tok: Tok::Ident(ref f), nl_before: false, .. } if f == "function") =>
            {
                self.advance()?;
                let f = self.function_kind(false, true)?;
                let name = f.name.clone().unwrap();
                if self.scopes.last().unwrap().function {
                    self.declare_var(&name)?;
                } else {
                    self.declare_lexical(&name)?;
                }
                Ok(Stmt::Function(f))
            }
            "class" => {
                let c = self.class(false)?;
                let name = c.name.clone().unwrap();
                self.declare_lexical(&name)?;
                Ok(Stmt::Class(c))
            }
            "import" if matches!(self.peek_next()?, Tok::Punct("(") | Tok::Punct(".")) => {
                self.expression_statement()
            }
            // Import/export declarations are only valid at the top level of a module.
            "import" | "export" => self.err(format!(
                "'{kw}' declarations may only appear at the top level of a module"
            )),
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
                let label = match &self.cur.tok {
                    Tok::Ident(l) if !self.cur.nl_before && !RESERVED.contains(&l.as_str()) => {
                        let l = l.clone();
                        self.advance()?;
                        Some(l)
                    }
                    _ => None,
                };
                match &label {
                    Some(l) => match self.labels.iter().rev().find(|(n, _)| n == l) {
                        None => return self.err(format!("undefined label '{l}'")),
                        Some((_, false)) if kw == "continue" => {
                            return self.err(format!("label '{l}' is not an iteration statement"))
                        }
                        _ => {}
                    },
                    None => {
                        if kw == "break" && self.loops == 0 && self.switches == 0 {
                            return self.err("break outside loop or switch");
                        }
                        if kw == "continue" && self.loops == 0 {
                            return self.err("continue outside loop");
                        }
                    }
                }
                self.semicolon()?;
                Ok(if kw == "break" {
                    Stmt::Break(label)
                } else {
                    Stmt::Continue(label)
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
                        let p = self.binding_pattern()?;
                        for n in p.bound_names() {
                            self.declare_lexical(&n)?;
                        }
                        param = Some(p);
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
                    if self.labels.iter().any(|(n, _)| *n == kw) {
                        return self.err(format!("duplicate label '{kw}'"));
                    }
                    if (self.in_async && kw == "await")
                        || ((self.in_generator || self.strict) && kw == "yield")
                        || kw.starts_with(crate::lexer::ESCAPED_RESERVED)
                    {
                        return self.err(format!("'{kw}' is not a valid label"));
                    }
                    let is_loop = self.label_is_loop();
                    self.advance()?;
                    self.advance()?;
                    self.labels.push((kw.clone(), is_loop));
                    let body = if self.is_kw("function") {
                        Err(ParseError::Unsupported(
                            "labelled function declarations (Annex B)",
                        ))
                    } else {
                        self.statement()
                    };
                    self.labels.pop();
                    return Ok(Stmt::Labeled(kw, Box::new(body?)));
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
            let pat = self.binding_pattern()?;
            for name in pat.bound_names() {
                if kind != VarKind::Var && name == "let" {
                    return self.err("let is disallowed as a lexically bound name");
                }
                match kind {
                    VarKind::Var => self.declare_var(&name)?,
                    _ => self.declare_lexical(&name)?,
                }
            }
            let init = if self.eat("=")? {
                Some(self.assign()?)
            } else {
                None
            };
            let for_in_of = decls.is_empty() && (self.is_kw("in") || self.is_kw("of"));
            if init.is_none() && !for_in_of {
                if kind == VarKind::Const {
                    return self.err("missing initializer in const declaration");
                }
                if !matches!(pat, Pattern::Ident(_)) {
                    return self.err("missing initializer in destructuring declaration");
                }
            }
            decls.push((pat, init));
            if !self.eat(",")? {
                break;
            }
        }
        Ok(Stmt::Var(kind, decls))
    }

    fn for_statement(&mut self) -> PResult<Stmt> {
        self.advance()?;
        let mut is_await = false;
        if self.is_kw("await") {
            if !self.in_async {
                return self.err("for await is only valid in async functions and async generators");
            }
            self.advance()?;
            is_await = true;
        }
        self.expect("(")?;
        self.push_scope(false);
        let covers_before = self.cover_inits;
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
                self.allow_cover = true;
                let e = self.expression()?;
                self.allow_cover = false;
                Stmt::Expr(e)
            };
            self.no_in = false;
            Some(Box::new(s))
        };
        if self.is_kw("in") || self.is_kw("of") {
            let of = self.is_kw("of");
            let left = match init.map(|b| *b) {
                Some(Stmt::Var(k, mut ds)) if ds.len() == 1 => {
                    let (p, i) = ds.pop().unwrap();
                    if i.is_some() {
                        if !of && k == VarKind::Var && matches!(p, Pattern::Ident(_)) {
                            return Err(ParseError::Unsupported(
                                "for-in var initializer (Annex B)",
                            ));
                        }
                        return self.err(
                            "for-in/of loop variable declaration may not have an initializer",
                        );
                    }
                    ForLeft::Decl(k, p)
                }
                Some(Stmt::Var(..)) => {
                    return self.err("only one variable may be declared in a for-in/of loop")
                }
                Some(Stmt::Expr(e)) => {
                    if of && !is_await && e == Expr::Ident("async".into()) {
                        return self.err("for (async of ...) is not allowed");
                    }
                    match e {
                        Expr::AssignPattern(..) | Expr::Assign(..) => {
                            return self.err("invalid for-in/of left-hand side")
                        }
                        Expr::Ident(_)
                        | Expr::Member(..)
                        | Expr::Index(..)
                        | Expr::Array(..)
                        | Expr::Object(_) => {}
                        _ => return self.err("invalid for-in/of left-hand side"),
                    }
                    ForLeft::Pattern(self.reinterpret_pattern(e)?)
                }
                _ => return self.err("invalid for-in/of left-hand side"),
            };
            if self.cover_inits > covers_before {
                return self.err("invalid shorthand property initializer");
            }
            self.advance()?;
            let right = if of {
                self.assign()?
            } else {
                self.expression()?
            };
            self.expect(")")?;
            self.loops += 1;
            let body = self.statement()?;
            self.loops -= 1;
            self.pop_scope();
            if is_await && !of {
                return self.err("for await requires an of clause");
            }
            return Ok(Stmt::ForIn {
                left,
                right,
                body: Box::new(body),
                of,
                is_await,
            });
        }
        if self.cover_inits > covers_before {
            return self.err("invalid shorthand property initializer");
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
    fn params(&mut self) -> PResult<Params> {
        self.expect("(")?;
        let saved = std::mem::replace(&mut self.no_in, false);
        let mut ps = vec![];
        let mut rest = None;
        while !self.eat(")")? {
            if self.eat("...")? {
                rest = Some(self.binding_pattern()?);
                self.expect(")")?;
                break;
            }
            ps.push(self.binding_element()?);
            if !self.is(")") {
                self.expect(",")?;
            }
        }
        self.no_in = saved;
        Ok((ps, rest))
    }

    fn function_body(
        &mut self,
        params: &Params,
        generator: bool,
        is_async: bool,
    ) -> PResult<(Vec<Stmt>, bool)> {
        let saved = (self.in_function, self.loops, self.switches, self.no_in);
        let saved_labels = std::mem::take(&mut self.labels);
        let saved_mode = (self.strict, self.in_generator, self.in_async);
        self.in_generator = generator;
        self.in_async = is_async;
        self.in_function = true;
        self.loops = 0;
        self.switches = 0;
        self.no_in = false;
        self.push_scope(true);
        let mut names = vec![];
        for (p, _) in &params.0 {
            p.names(&mut names);
        }
        if let Some(r) = &params.1 {
            r.names(&mut names);
        }
        for n in names {
            self.scopes.last_mut().unwrap().vars.insert(n);
        }
        self.expect("{")?;
        let own_strict = self.directive_prologue();
        if own_strict {
            let simple = params.1.is_none()
                && params
                    .0
                    .iter()
                    .all(|(p, d)| matches!(p, Pattern::Ident(_)) && d.is_none());
            if !simple {
                return self
                    .err("\"use strict\" not allowed in function with non-simple parameters");
            }
        }
        self.strict |= own_strict;
        let strict = self.strict;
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
        (self.strict, self.in_generator, self.in_async) = saved_mode;
        self.labels = saved_labels;
        Ok((out, strict))
    }

    /// Record a reference to a private name (validated when the outermost class ends).
    fn use_private(&mut self, n: &str) -> PResult<()> {
        let line = self.cur.line;
        match self.private_scopes.last_mut() {
            Some((_, refs)) => {
                refs.push((n.to_string(), line));
                Ok(())
            }
            None => self.err(format!("reference to undeclared private name #{n}")),
        }
    }

    /// `super` is current: super.x, super[x] or super(args).
    fn super_expr(&mut self) -> PResult<Expr> {
        self.advance()?;
        if self.is("(") {
            if !self.allow_super_call {
                return self.err("'super' call is only valid in derived class constructors");
            }
            let a = self.args()?;
            return Ok(Expr::SuperCall(a));
        }
        if !self.in_method {
            return self.err("'super' keyword unexpected here");
        }
        if self.eat(".")? {
            if matches!(self.cur.tok, Tok::Private(_)) {
                return self.err("unexpected private name after super");
            }
            let n = self.property_name_after_dot()?;
            return Ok(Expr::SuperMember(n));
        }
        if self.eat("[")? {
            let saved = std::mem::replace(&mut self.no_in, false);
            let k = self.expression()?;
            self.no_in = saved;
            self.expect("]")?;
            return Ok(Expr::SuperIndex(Box::new(k)));
        }
        self.err("'super' keyword unexpected here")
    }

    /// ClassDeclaration / ClassExpression (15.7); `class` is current.
    fn class(&mut self, expr: bool) -> PResult<Rc<Class>> {
        self.advance()?;
        let saved_strict = self.strict;
        self.strict = true;
        let r = self.class_inner(expr);
        self.strict = saved_strict;
        r
    }

    fn class_inner(&mut self, expr: bool) -> PResult<Rc<Class>> {
        let name = if matches!(self.cur.tok, Tok::Ident(_)) && !self.is_kw("extends") {
            Some(self.binding_ident()?)
        } else if expr {
            None
        } else {
            return self.err("class declaration requires a name");
        };
        let heritage = if self.is_kw("extends") {
            self.advance()?;
            Some(Box::new(self.call_expr()?))
        } else {
            None
        };
        self.expect("{")?;
        self.private_scopes.push((HashSet::new(), vec![]));
        let r = self.class_body(heritage.is_some());
        let (declared, refs) = self.private_scopes.pop().unwrap();
        let (ctor, elements) = r?;
        for (n, line) in refs {
            if declared.contains(&n) {
                continue;
            }
            match self.private_scopes.last_mut() {
                Some((_, outer)) => outer.push((n, line)),
                None => {
                    return Err(ParseError::SyntaxError(
                        format!("reference to undeclared private name #{n}"),
                        line,
                    ))
                }
            }
        }
        Ok(Rc::new(Class {
            name,
            heritage,
            ctor,
            elements,
        }))
    }

    #[allow(clippy::type_complexity)]
    fn class_body(&mut self, derived: bool) -> PResult<(Option<Rc<Function>>, Vec<ClassElement>)> {
        let mut ctor = None;
        let mut elements = vec![];
        // Private names: kind per name ("field", "method", "get", "set", "accessor") + static.
        let mut privates: HashMap<String, (String, bool)> = HashMap::new();
        loop {
            if self.eat(";")? {
                continue;
            }
            if self.eat("}")? {
                break;
            }
            if self.cur.tok == Tok::Eof {
                return self.err("unexpected end of input in class body");
            }
            let modifier_follows = |t: &Token| {
                !matches!(t.tok, Tok::Punct("(" | "=" | ";" | "}")) && t.tok != Tok::Eof
            };
            let mut is_static = false;
            if self.is_kw("static") {
                let n = self.peek_token()?;
                if modifier_follows(&n) {
                    self.advance()?;
                    is_static = true;
                }
            }
            if is_static && self.is("{") {
                elements.push(ClassElement::StaticBlock(self.static_block()?));
                continue;
            }
            let mut is_async = false;
            let mut generator = false;
            let mut kind = PropKind::Init;
            if self.is_kw("async") {
                let n = self.peek_token()?;
                if modifier_follows(&n) && !n.nl_before {
                    self.advance()?;
                    is_async = true;
                }
            }
            if self.eat("*")? {
                generator = true;
            }
            if !is_async && !generator && (self.is_kw("get") || self.is_kw("set")) {
                let n = self.peek_token()?;
                if modifier_follows(&n) {
                    kind = if self.is_kw("get") {
                        PropKind::Get
                    } else {
                        PropKind::Set
                    };
                    self.advance()?;
                }
            }
            let t = self.advance()?;
            let key = match t.tok {
                Tok::Private(n) => {
                    if n == "constructor" {
                        return self.err("#constructor is not a valid private name");
                    }
                    ClassKey::Private(n)
                }
                tok => {
                    let t = Token { tok, ..t };
                    match self.property_key(t)?.0 {
                        PropKey::Named(n) => ClassKey::Named(n),
                        PropKey::Computed(e) => ClassKey::Computed(e),
                    }
                }
            };
            let named = |k: &ClassKey, s: &str| matches!(k, ClassKey::Named(n) if *n == s.encode_utf16().collect::<Vec<_>>());
            if self.is("(") {
                let is_ctor = !is_static && named(&key, "constructor");
                if is_ctor && (kind != PropKind::Init || generator || is_async) {
                    return self
                        .err("class constructor may not be an accessor, generator or async");
                }
                if is_static && named(&key, "prototype") {
                    return self.err("classes may not have a static property named 'prototype'");
                }
                let fname = match &key {
                    ClassKey::Named(n) => Some(String::from_utf16_lossy(n)),
                    ClassKey::Private(n) => Some(format!("#{n}")),
                    ClassKey::Computed(_) => None,
                };
                let fname = fname.map(|n| match kind {
                    PropKind::Get => format!("get {n}"),
                    PropKind::Set => format!("set {n}"),
                    _ => n,
                });
                self.ctor_super = is_ctor && derived;
                let f = self.function_rest(fname, false, generator, true, is_async)?;
                let n = f.params.len() + f.rest.is_some() as usize * 2;
                if kind == PropKind::Get && n != 0 {
                    return self.err("getter must have no parameters");
                }
                if kind == PropKind::Set && n != 1 {
                    return self.err("setter must have exactly one parameter");
                }
                if is_ctor {
                    if ctor.is_some() {
                        return self.err("a class may only have one constructor");
                    }
                    ctor = Some(f);
                    continue;
                }
                if let ClassKey::Private(n) = &key {
                    let k = match kind {
                        PropKind::Get => "get",
                        PropKind::Set => "set",
                        _ => "method",
                    };
                    self.declare_private(&mut privates, n, k, is_static)?;
                }
                elements.push(ClassElement::Method {
                    key,
                    func: f,
                    kind,
                    is_static,
                });
                continue;
            }
            if kind != PropKind::Init || generator || is_async {
                return self.err("expected ( after class method name");
            }
            if named(&key, "constructor") || (is_static && named(&key, "prototype")) {
                return self.err("invalid class field name");
            }
            if let ClassKey::Private(n) = &key {
                self.declare_private(&mut privates, n, "field", is_static)?;
            }
            let value = if self.eat("=")? {
                Some(self.field_initializer()?)
            } else {
                None
            };
            if !self.eat(";")? && !self.is("}") && !self.cur.nl_before {
                return self.err(format!(
                    "expected ; after class field but found {}",
                    describe(&self.cur.tok)
                ));
            }
            elements.push(ClassElement::Field {
                key,
                value,
                is_static,
            });
        }
        let declared: HashSet<String> = privates.into_keys().collect();
        self.private_scopes.last_mut().unwrap().0 = declared;
        Ok((ctor, elements))
    }

    fn declare_private(
        &self,
        privates: &mut HashMap<String, (String, bool)>,
        n: &str,
        kind: &str,
        is_static: bool,
    ) -> PResult<()> {
        match privates.get(n) {
            None => {
                privates.insert(n.to_string(), (kind.to_string(), is_static));
                Ok(())
            }
            Some((k, st))
                if *st == is_static
                    && ((k == "get" && kind == "set") || (k == "set" && kind == "get")) =>
            {
                privates.insert(n.to_string(), ("accessor".into(), is_static));
                Ok(())
            }
            _ => self.err(format!("duplicate private name #{n}")),
        }
    }

    /// A field initializer: an AssignmentExpression evaluated like a method body.
    fn field_initializer(&mut self) -> PResult<Expr> {
        let saved = (
            self.in_method,
            self.allow_super_call,
            self.new_target_ok,
            self.in_field_init,
            self.in_generator,
            self.in_async,
            self.in_function,
            self.in_static_block,
        );
        self.in_method = true;
        self.allow_super_call = false;
        self.new_target_ok = true;
        self.in_field_init = true;
        self.in_generator = false;
        self.in_async = false;
        self.in_function = true;
        self.in_static_block = false;
        let saved_labels = std::mem::take(&mut self.labels);
        let e = self.assign();
        self.labels = saved_labels;
        (
            self.in_method,
            self.allow_super_call,
            self.new_target_ok,
            self.in_field_init,
            self.in_generator,
            self.in_async,
            self.in_function,
            self.in_static_block,
        ) = saved;
        e
    }

    /// `static { ... }` (15.7.13): a method-like body without parameters.
    fn static_block(&mut self) -> PResult<Rc<Function>> {
        let saved = (
            self.in_method,
            self.allow_super_call,
            self.new_target_ok,
            self.in_field_init,
            self.in_static_block,
        );
        self.in_method = true;
        self.allow_super_call = false;
        self.new_target_ok = true;
        self.in_field_init = true;
        self.in_static_block = true;
        let body = self.function_body(&(vec![], None), false, false);
        (
            self.in_method,
            self.allow_super_call,
            self.new_target_ok,
            self.in_field_init,
            self.in_static_block,
        ) = saved;
        let (body, _) = body?;
        Ok(Rc::new(Function {
            name: Some("static".into()),
            params: vec![],
            rest: None,
            body,
            arrow: false,
            strict: true,
            binds_self: false,
            generator: false,
            is_async: false,
            method: true,
        }))
    }

    /// `function` keyword is current. `expr` allows an anonymous function.
    fn function(&mut self, expr: bool) -> PResult<Rc<Function>> {
        self.function_kind(expr, false)
    }

    /// `function` keyword is current (after `async` when is_async).
    fn function_kind(&mut self, expr: bool, is_async: bool) -> PResult<Rc<Function>> {
        self.advance()?;
        let generator = self.eat("*")?;
        let name = if matches!(self.cur.tok, Tok::Ident(_)) {
            // A generator expression's own name is parsed with [Yield] of the expression itself.
            let saved = (self.in_generator, self.in_async);
            if expr {
                self.in_generator = generator;
                self.in_async = is_async;
            }
            let n = self.binding_ident();
            (self.in_generator, self.in_async) = saved;
            Some(n?)
        } else if expr {
            None
        } else {
            return self.err("function declaration requires a name");
        };
        let binds_self = expr && name.is_some();
        self.function_rest(name, binds_self, generator, false, is_async)
    }

    fn method_rest(&mut self, name: Option<String>, binds_self: bool) -> PResult<Rc<Function>> {
        self.function_rest(name, binds_self, false, true, false)
    }

    fn function_rest(
        &mut self,
        name: Option<String>,
        binds_self: bool,
        generator: bool,
        method: bool,
        is_async: bool,
    ) -> PResult<Rc<Function>> {
        let saved = (self.in_generator, self.in_async, self.in_method);
        let saved_ctx = (
            self.allow_super_call,
            self.new_target_ok,
            self.in_field_init,
            self.in_static_block,
        );
        self.allow_super_call = std::mem::take(&mut self.ctor_super);
        self.new_target_ok = true;
        self.in_field_init = false;
        self.in_static_block = false;
        self.in_generator = generator;
        self.in_async = is_async;
        self.in_method = method;
        let params = self.params();
        (self.in_generator, self.in_async) = (saved.0, saved.1);
        let params = params.inspect_err(|_| {
            self.in_method = saved.2;
            (
                self.allow_super_call,
                self.new_target_ok,
                self.in_field_init,
                self.in_static_block,
            ) = saved_ctx;
        })?;
        if generator && params_contain_yield(&params) {
            return self.err("yield expression not allowed in formal parameters");
        }
        if is_async && params_contain_await(&params) {
            return self.err("await expression not allowed in formal parameters");
        }
        let body = self.function_body(&params, generator, is_async);
        self.in_method = saved.2;
        (
            self.allow_super_call,
            self.new_target_ok,
            self.in_field_init,
            self.in_static_block,
        ) = saved_ctx;
        let (body, strict) = body?;
        let simple = params.1.is_none()
            && params
                .0
                .iter()
                .all(|(p, d)| matches!(p, Pattern::Ident(_)) && d.is_none());
        if strict || !simple || method {
            self.check_duplicate_params(&params)?;
        }
        if strict {
            for n in params_names(&params) {
                self.check_strict_param(&n)?;
            }
            if let Some(n) = &name {
                if !method && (n == "eval" || n == "arguments") {
                    return self.err(format!("'{n}' may not be a function name in strict mode"));
                }
            }
        }
        Ok(Rc::new(Function {
            name,
            params: params.0,
            rest: params.1,
            body,
            arrow: false,
            strict,
            binds_self,
            generator,
            is_async,
            method,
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

    fn arrow(&mut self, params: Params) -> PResult<Expr> {
        self.arrow_kind(params, false)
    }

    fn check_duplicate_params(&self, params: &Params) -> PResult<()> {
        let names = params_names(params);
        let mut seen = HashSet::new();
        for n in names {
            if !seen.insert(n.clone()) {
                return self.err(format!("duplicate parameter name '{n}'"));
            }
        }
        Ok(())
    }

    fn check_strict_param(&self, n: &str) -> PResult<()> {
        if n == "eval" || n == "arguments" {
            return self.err(format!("'{n}' may not be a parameter name in strict mode"));
        }
        Ok(())
    }

    fn arrow_kind(&mut self, params: Params, is_async: bool) -> PResult<Expr> {
        self.check_duplicate_params(&params)?;
        if is_async && params_contain_await(&params) {
            return self.err("await expression not allowed in formal parameters");
        }
        // cur is "=>"
        if self.cur.nl_before {
            return self.err("line terminator before =>");
        }
        self.advance()?;
        let (body, strict) = if self.is("{") {
            self.function_body(&params, false, is_async)?
        } else {
            let saved = (
                self.in_function,
                self.no_in,
                self.in_generator,
                self.in_async,
            );
            let saved_labels = std::mem::take(&mut self.labels);
            self.in_function = true;
            self.in_generator = false;
            self.in_async = is_async;
            let e = self.assign()?;
            (
                self.in_function,
                self.no_in,
                self.in_generator,
                self.in_async,
            ) = saved;
            self.labels = saved_labels;
            (vec![Stmt::Return(Some(e))], self.strict)
        };
        Ok(Expr::Function(Rc::new(Function {
            name: None,
            params: params.0,
            rest: params.1,
            body,
            arrow: true,
            strict,
            binds_self: false,
            generator: false,
            is_async,
            method: false,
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
        if self.in_generator && self.is_kw("yield") {
            return self.yield_expr();
        }
        // Arrow functions.
        if let Tok::Ident(name) = self.cur.tok.clone() {
            if name == "async" {
                let n = self.peek_token()?;
                if !n.nl_before {
                    match &n.tok {
                        // async x => ...
                        Tok::Ident(k) if !RESERVED.contains(&k.as_str()) && k != "function" => {
                            self.advance()?;
                            let saved = self.in_async;
                            self.in_async = true;
                            let p = self.binding_ident();
                            self.in_async = saved;
                            let p = p?;
                            if !self.is("=>") {
                                return self.err("expected => after async arrow parameter");
                            }
                            return self.arrow_kind((vec![(Pattern::Ident(p), None)], None), true);
                        }
                        // async (...) => ... or a call of a function named async
                        Tok::Punct("(") => {
                            self.advance()?;
                            if self.arrow_ahead() {
                                let saved = self.in_async;
                                self.in_async = true;
                                let params = self.params();
                                self.in_async = saved;
                                return self.arrow_kind(params?, true);
                            }
                            self.injected_primary = Some(Expr::Ident("async".into()));
                        }
                        _ => {}
                    }
                }
            }
            if !RESERVED.contains(&name.as_str()) && matches!(self.peek_next()?, Tok::Punct("=>")) {
                let n = self.binding_ident()?;
                return self.arrow((vec![(Pattern::Ident(n), None)], None));
            }
        }
        if self.is("(") && self.arrow_ahead() {
            let params = self.params()?;
            return self.arrow(params);
        }
        let allow = std::mem::replace(&mut self.allow_cover, false);
        let before = self.cover_inits;
        let lhs = self.conditional()?;
        let is_assign = self.is("=");
        if !is_assign && !allow && self.cover_inits > before {
            return self.err("invalid shorthand property initializer");
        }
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
            Expr::Ident(_)
            | Expr::Member(..)
            | Expr::Index(..)
            | Expr::PrivateMember(..)
            | Expr::SuperMember(_)
            | Expr::SuperIndex(_) => {}
            Expr::Object(_) | Expr::Array(..) if op == "=" => {
                let p = self.reinterpret_pattern(lhs)?;
                self.advance()?;
                let rhs = self.assign()?;
                return Ok(Expr::AssignPattern(Box::new(p), Box::new(rhs)));
            }
            _ => return self.err("invalid assignment target"),
        }
        self.advance()?;
        let rhs = self.assign()?;
        Ok(Expr::Assign(op, Box::new(lhs), Box::new(rhs)))
    }

    /// YieldExpression (15.5): `yield`, `yield AssignmentExpression`, `yield* AssignmentExpression`.
    fn yield_expr(&mut self) -> PResult<Expr> {
        self.advance()?;
        if self.cur.nl_before {
            return Ok(Expr::Yield(None, false));
        }
        if self.eat("*")? {
            let e = self.assign()?;
            return Ok(Expr::Yield(Some(Box::new(e)), true));
        }
        let ends = matches!(
            self.cur.tok,
            Tok::Punct(")" | "]" | "}" | "," | ";" | ":") | Tok::Eof
        ) || self.is_kw("in")
            || self.is_kw("of");
        if ends {
            return Ok(Expr::Yield(None, false));
        }
        let e = self.assign()?;
        Ok(Expr::Yield(Some(Box::new(e)), false))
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
        let mut left = match self.cur.tok.clone() {
            // `#x in obj` (13.10.1): only valid as the left operand of `in`.
            Tok::Private(n)
                if min <= 8 && matches!(self.peek_next()?, Tok::Ident(ref k) if k == "in") =>
            {
                self.advance()?;
                self.advance()?;
                self.use_private(&n)?;
                let (r, _) = self.binary(9)?;
                Expr::PrivateIn(n, Box::new(r))
            }
            _ => self.unary()?,
        };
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
        if self.in_async && self.is_kw("await") {
            self.advance()?;
            let a = self.unary()?;
            return Ok(Expr::Await(Box::new(a)));
        }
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
            if op == "delete" {
                if matches!(a, Expr::PrivateMember(..)) {
                    return self.err("private fields cannot be deleted");
                }
                if let Expr::Optional(x) = &a {
                    if matches!(**x, Expr::PrivateMember(..) | Expr::OptPrivate(..)) {
                        return self.err("private fields cannot be deleted");
                    }
                }
                if self.strict && matches!(a, Expr::Ident(_)) {
                    return self.err("delete of an unqualified identifier in strict mode");
                }
            }
            return Ok(Expr::Unary(op, Box::new(a)));
        }
        if self.is("++") || self.is("--") {
            let op = if self.is("++") { "++" } else { "--" };
            self.advance()?;
            let t = self.unary()?;
            if !matches!(
                t,
                Expr::Ident(_)
                    | Expr::Member(..)
                    | Expr::Index(..)
                    | Expr::PrivateMember(..)
                    | Expr::SuperMember(_)
                    | Expr::SuperIndex(_)
            ) {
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
            if !matches!(
                e,
                Expr::Ident(_)
                    | Expr::Member(..)
                    | Expr::Index(..)
                    | Expr::PrivateMember(..)
                    | Expr::SuperMember(_)
                    | Expr::SuperIndex(_)
            ) {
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
            if self.eat("...")? {
                let e = self.assign()?;
                out.push(Expr::Spread(Box::new(e)));
            } else {
                out.push(self.assign()?);
            }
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
        let mut in_chain = false;
        loop {
            if self.is(".") {
                self.advance()?;
                if let Tok::Private(n) = self.cur.tok.clone() {
                    self.advance()?;
                    self.use_private(&n)?;
                    e = Expr::PrivateMember(Box::new(e), n);
                    continue;
                }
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
            } else if calls && self.is("?.") {
                self.advance()?;
                in_chain = true;
                e = if self.is("(") {
                    let a = self.args()?;
                    Expr::OptCall(Box::new(e), a)
                } else if self.is("[") {
                    self.advance()?;
                    let saved = self.no_in;
                    self.no_in = false;
                    let i = self.expression()?;
                    self.no_in = saved;
                    self.expect("]")?;
                    Expr::OptIndex(Box::new(e), Box::new(i))
                } else if let Tok::Private(n) = self.cur.tok.clone() {
                    self.advance()?;
                    self.use_private(&n)?;
                    Expr::OptPrivate(Box::new(e), n)
                } else if matches!(self.cur.tok, Tok::Template(..)) {
                    return self.err("tagged template cannot be used in an optional chain");
                } else {
                    let n = self.property_name_after_dot()?;
                    Expr::OptMember(Box::new(e), n)
                };
            } else if let Tok::Template(..) = self.cur.tok {
                if in_chain {
                    return self.err("tagged template cannot be used in an optional chain");
                }
                let (site, xs) = self.tagged_template()?;
                e = Expr::TaggedTemplate(Box::new(e), site, xs);
            } else {
                return Ok(if in_chain {
                    Expr::Optional(Box::new(e))
                } else {
                    e
                });
            }
        }
    }

    /// Template literal after a tag: cooked strings may be undefined (NotEscapeSequence).
    fn tagged_template(&mut self) -> PResult<(Rc<crate::ast::TemplateSite>, Vec<Expr>)> {
        let Tok::Template(c, r, tail) = self.cur.tok.clone() else {
            unreachable!()
        };
        let mut cooked = vec![c];
        let mut raw = vec![r];
        let mut exprs = vec![];
        let mut done = tail;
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
            let Tok::Template(c, r, tail) = t.tok.clone() else {
                unreachable!()
            };
            cooked.push(c);
            raw.push(r);
            done = tail;
            self.cur = t;
            self.advance()?;
        }
        Ok((Rc::new(crate::ast::TemplateSite { cooked, raw }), exprs))
    }

    fn new_expr(&mut self) -> PResult<Expr> {
        if self.is_kw("new") {
            self.enter()?;
            self.advance()?;
            if self.eat(".")? {
                if !self.is_kw("target") {
                    return self.err("expected new.target");
                }
                if !self.new_target_ok {
                    return self.err("new.target expression is not allowed here");
                }
                self.advance()?;
                self.leave();
                return self.member_tail(Expr::NewTarget, false);
            }
            // `new import(...)` is not a valid NewExpression (ImportCall is not a MemberExpression).
            if self.is_kw("import") && !matches!(self.peek_next()?, Tok::Punct(".")) {
                return self.err("Cannot use new with import");
            }
            let callee = self.new_expr()?;
            if self.is("?.") {
                return self.err("invalid optional chain from new expression");
            }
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
        if let Some(e) = self.injected_primary.take() {
            return Ok(e);
        }
        let t = self.cur.tok.clone();
        match t {
            Tok::Num(n) => {
                self.advance()?;
                Ok(Expr::Num(n))
            }
            Tok::Big(b) => {
                self.advance()?;
                Ok(Expr::Big(b))
            }
            Tok::Str(s) => {
                self.advance()?;
                Ok(Expr::Str(s))
            }
            Tok::Template(s, _, tail) => {
                let Some(s) = s else {
                    return self.err("invalid escape sequence in template");
                };
                self.template(s, tail)
            }
            Tok::Punct("(") => {
                self.advance()?;
                let saved = self.no_in;
                self.no_in = false;
                let e = self.expression()?;
                self.no_in = saved;
                self.expect(")")?;
                // A parenthesized literal is not a destructuring pattern: wrap it so that
                // reinterpretation as an assignment target fails.
                Ok(match e {
                    Expr::Object(_) | Expr::Array(..) => Expr::Seq(vec![e]),
                    e => e,
                })
            }
            Tok::Punct("[") => {
                self.advance()?;
                let saved = self.no_in;
                self.no_in = false;
                let mut xs = vec![];
                let mut spread_comma = false;
                loop {
                    if self.eat("]")? {
                        break;
                    }
                    if self.is(",") {
                        self.advance()?;
                        xs.push(None);
                        continue;
                    }
                    let spread = self.eat("...")?;
                    self.allow_cover = true;
                    let e = self.assign()?;
                    self.allow_cover = false;
                    xs.push(Some(if spread { Expr::Spread(Box::new(e)) } else { e }));
                    if !self.is("]") {
                        self.expect(",")?;
                        spread_comma |= spread;
                    }
                }
                self.no_in = saved;
                Ok(Expr::Array(xs, spread_comma))
            }
            Tok::Punct("{") => self.object(),
            Tok::Regex(body, flags) => {
                // Early errors: the pattern and flags must parse (13.2.7.2).
                match crate::regexp::Flags::parse(&flags)
                    .and_then(|f| crate::regexp::compile(&body, f))
                {
                    Ok(_) => {}
                    Err(crate::regexp::ReError::Syntax(m)) => return self.err(m),
                    Err(crate::regexp::ReError::Unsupported(u)) => {
                        return Err(ParseError::Unsupported(u))
                    }
                }
                self.advance()?;
                Ok(Expr::RegExp(body, flags))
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
                "async" if matches!(self.peek_token()?, Token { tok: Tok::Ident(ref f), nl_before: false, .. } if f == "function") =>
                {
                    self.advance()?;
                    Ok(Expr::Function(self.function_kind(true, true)?))
                }
                "class" => Ok(Expr::Class(self.class(true)?)),
                "super" => self.super_expr(),
                "import" => {
                    self.advance()?;
                    if self.eat(".")? {
                        if (self.is_kw("source") || self.is_kw("defer")) && !self.cur.escaped {
                            return Err(ParseError::Unsupported(
                                "import.source / import.defer (proposals)",
                            ));
                        }
                        if !self.is_kw("meta") || self.cur.escaped {
                            return self.err("expected 'meta' after 'import.'");
                        }
                        if !self.module {
                            return self.err("import.meta is only valid in module code");
                        }
                        self.advance()?;
                        return Ok(Expr::Ident("%meta".into()));
                    }
                    if !self.eat("(")? {
                        return self.err("unexpected 'import'");
                    }
                    let saved = self.no_in;
                    self.no_in = false;
                    let spec = self.assign()?;
                    let mut args = vec![spec];
                    if self.eat(",")? && !self.is(")") {
                        args.push(self.assign()?);
                        self.eat(",")?;
                    }
                    self.no_in = saved;
                    self.expect(")")?;
                    Ok(Expr::Call(Box::new(Expr::Ident("%import".into())), args))
                }
                _ if RESERVED.contains(&k.as_str()) => self.err(format!("unexpected keyword {k}")),
                _ => {
                    if k.starts_with(crate::lexer::ESCAPED_RESERVED) {
                        return self.err("keywords cannot contain escape sequences");
                    }
                    if self.in_field_init && k == "arguments" {
                        return self.err("'arguments' is not allowed in class field initializers or static blocks");
                    }
                    if (self.in_async && k == "await")
                        || (self.in_generator && k == "yield")
                        || (self.in_static_block && k == "await")
                    {
                        return self.err(format!("unexpected '{k}'"));
                    }
                    if self.strict && k == "yield" {
                        return self.err("'yield' is reserved in strict mode");
                    }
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
            let Tok::Template(s, _, tail) = t.tok.clone() else {
                unreachable!()
            };
            let Some(s) = s else {
                return self.err("invalid escape sequence in template");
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
            if self.eat("...")? {
                self.allow_cover = true;
                let value = self.assign()?;
                self.allow_cover = false;
                props.push(Prop {
                    key: PropKey::Named(vec![]),
                    value,
                    kind: PropKind::Spread,
                    method: false,
                });
                if !self.is("}") {
                    self.expect(",")?;
                }
                continue;
            }
            let generator_method = self.eat("*")?;
            let mut is_async_method = false;
            let mut async_gen_method = false;
            let mut t = self.advance()?;
            let mut kind = PropKind::Init;
            if let (Tok::Ident(s), false) = (&t.tok, generator_method) {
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
                } else if s == "async" && !plain && !self.cur.nl_before {
                    is_async_method = true;
                    async_gen_method = self.eat("*")?;
                    t = self.advance()?;
                }
            }
            let (key, ident) = self.property_key(t)?;
            let mut method = false;
            let method_name = match &key {
                PropKey::Named(k) => Some(String::from_utf16_lossy(k)),
                _ => None,
            };
            let value = if generator_method {
                if !self.is("(") {
                    return self.err("expected ( after generator method name");
                }
                method = true;
                Expr::Function(self.function_rest(method_name, false, true, true, false)?)
            } else if kind != PropKind::Init {
                let prefix = if kind == PropKind::Get {
                    "get "
                } else {
                    "set "
                };
                let f = self.method_rest(method_name.map(|n| format!("{prefix}{n}")), false)?;
                let n = f.params.len() + f.rest.is_some() as usize * 2;
                if kind == PropKind::Get && n != 0 {
                    return self.err("getter must have no parameters");
                }
                if kind == PropKind::Set && n != 1 {
                    return self.err("setter must have exactly one parameter");
                }
                Expr::Function(f)
            } else if self.eat(":")? {
                self.allow_cover = true;
                let v = self.assign()?;
                self.allow_cover = false;
                v
            } else if self.is("(") {
                method = true;
                Expr::Function(self.function_rest(
                    method_name,
                    false,
                    async_gen_method,
                    true,
                    is_async_method,
                )?)
            } else if let Some(id) = ident.filter(|i| !RESERVED.contains(&i.as_str())) {
                if self.eat("=")? {
                    let d = self.assign()?;
                    self.cover_inits += 1;
                    Expr::CoverInit(id, Box::new(d))
                } else {
                    Expr::Ident(id)
                }
            } else {
                return self.err(format!("expected : but found {}", describe(&self.cur.tok)));
            };
            props.push(Prop {
                key,
                value,
                kind,
                method,
            });
            if !self.is("}") {
                self.expect(",")?;
            }
        }
        self.no_in = saved;
        Ok(Expr::Object(props))
    }
}

/// Early error helper: an async function's formal parameters may not contain AwaitExpressions.
fn params_contain_await(p: &Params) -> bool {
    contains_in_params(p, &|e| matches!(e, Expr::Await(_)))
}

/// Early error helper: a generator's formal parameters may not contain YieldExpressions.
fn params_contain_yield(p: &Params) -> bool {
    contains_in_params(p, &|e| matches!(e, Expr::Yield(..)))
}

fn contains_in_params(p: &Params, hit: &dyn Fn(&Expr) -> bool) -> bool {
    fn pat(p: &Pattern, hit: &dyn Fn(&Expr) -> bool) -> bool {
        let ex = |e: &Expr| expr(e, hit);
        match p {
            Pattern::Ident(_) => false,
            Pattern::Target(e) => ex(e),
            Pattern::Array { elems, rest } => {
                elems
                    .iter()
                    .flatten()
                    .any(|(p, d)| pat(p, hit) || d.as_ref().is_some_and(ex))
                    || rest.as_deref().is_some_and(|r| pat(r, hit))
            }
            Pattern::Object { props, rest } => {
                props.iter().any(|(k, p, d)| {
                    matches!(k, PropKey::Computed(e) if ex(e))
                        || pat(p, hit)
                        || d.as_ref().is_some_and(ex)
                }) || rest.as_deref().is_some_and(|r| pat(r, hit))
            }
        }
    }
    fn expr(e: &Expr, hit: &dyn Fn(&Expr) -> bool) -> bool {
        // Only direct occurrences matter (nested functions have their own parameters).
        let ex = |e: &Expr| expr(e, hit);
        hit(e)
            || match e {
                Expr::Binary(_, a, b) | Expr::Logical(_, a, b) | Expr::Assign(_, a, b) => {
                    ex(a) || ex(b)
                }
                Expr::Unary(_, a) | Expr::Spread(a) | Expr::Await(a) => ex(a),
                Expr::Yield(Some(a), _) => ex(a),
                Expr::Cond(a, b, c) => ex(a) || ex(b) || ex(c),
                Expr::Call(f, xs) | Expr::New(f, xs) => ex(f) || xs.iter().any(ex),
                Expr::Array(xs, _) => xs.iter().flatten().any(ex),
                Expr::Seq(xs) => xs.iter().any(ex),
                Expr::Member(o, _) => ex(o),
                Expr::Index(o, k) => ex(o) || ex(k),
                Expr::Object(ps) => ps
                    .iter()
                    .any(|p| ex(&p.value) || matches!(&p.key, PropKey::Computed(k) if ex(k))),
                Expr::Template(_, xs) => xs.iter().any(ex),
                Expr::AssignPattern(p, v) => pat(p, hit) || ex(v),
                Expr::TaggedTemplate(f, _, xs) | Expr::OptCall(f, xs) => ex(f) || xs.iter().any(ex),
                Expr::Optional(a) | Expr::OptMember(a, _) | Expr::OptPrivate(a, _) => ex(a),
                Expr::OptIndex(a, b) => ex(a) || ex(b),
                _ => false,
            }
    }
    p.0.iter()
        .any(|(p, d)| pat(p, hit) || d.as_ref().is_some_and(|e| expr(e, hit)))
        || p.1.as_ref().is_some_and(|r| pat(r, hit))
}

fn params_names(p: &Params) -> Vec<String> {
    let mut v = vec![];
    for (pat, _) in &p.0 {
        pat.names(&mut v);
    }
    if let Some(r) = &p.1 {
        r.names(&mut v);
    }
    v
}
