use crate::ast::sexpr;
use crate::parser::{parse_script, ParseError};

fn p(s: &str) -> String {
    match parse_script(s) {
        Ok(prog) => sexpr(&prog),
        Err(e) => format!("ERR {e:?}"),
    }
}

#[test]
fn literals_and_precedence() {
    assert_eq!(p("1 + 2 * 3;"), "(expr (+ 1 (* 2 3)))");
    assert_eq!(p("(1 + 2) * 3"), "(expr (* (+ 1 2) 3))");
    assert_eq!(p("2 ** 3 ** 2"), "(expr (** 2 (** 3 2)))");
    assert_eq!(p("a = b = c"), "(expr (= a (= b c)))");
    assert_eq!(
        p("a ?? b || c"),
        "ERR SyntaxError(\"cannot mix ?? with || or && without parentheses\", 1)"
    );
    assert_eq!(
        p("x ? y : z, 0x1F, 1e3, .5, 0b101, 1_000"),
        "(expr (seq (? x y z) 31 1000 0.5 5 1000))"
    );
    assert_eq!(
        p("'a\\n\\u0041\\u{1F600}' + \"b\""),
        "(expr (+ \"a\\nA\\u{d83d}\\u{de00}\" \"b\"))"
    );
}

#[test]
fn declarations_functions_and_closures() {
    assert_eq!(
        p("let x = 1, y; const z = 2; var w;"),
        "(let (x 1) (y)) (const (z 2)) (var (w))"
    );
    assert_eq!(
        p("function f(a, b = 2) { return a + b }"),
        "(function f (a (b 2)) (return (+ a b)))"
    );
    assert_eq!(p("const g = (a) => a * 2; h = x => { return x }; k = () => 1"), "(const (g (arrow (a) (return (* a 2))))) (expr (= h (arrow (x) (return x)))) (expr (= k (arrow () (return 1))))");
}

#[test]
fn control_flow() {
    assert_eq!(
        p("if (a) b(); else { c[0] = d.e } while (i < 3) i++; for (let i = 0; i < n; i += 1) { continue } do x--; while (x)"),
        "(if a (expr (call b)) (block (expr (= (index c 0) (. d e))))) (while (< i 3) (expr (post++ i))) (for (let (i 0)) (< i n) (+= i 1) (block (continue))) (do (expr (post-- x)) x)"
    );
    assert_eq!(
        p("try { throw new Error('x') } catch (e) { } finally { f() }"),
        "(try (block (throw (new Error \"x\"))) e (block) (block (expr (call f))))"
    );
    assert_eq!(
        p("switch (x) { case 1: a(); break; default: b() }"),
        "(switch x (case 1 (expr (call a)) (break)) (default (expr (call b))))"
    );
}

#[test]
fn objects_arrays_templates() {
    assert_eq!(
        p("({a: 1, 'b': 2, c, d() { return 1 }, [k]: 3})"),
        "(expr (obj (a 1) (b 2) (c c) (d (function d () (return 1))) ([k] 3)))"
    );
    assert_eq!(p("[1, , 2]"), "(expr (arr 1 hole 2))");
    assert_eq!(
        p("`a${x}b${y + 1}`"),
        "(expr (tpl \"a\" x \"b\" (+ y 1) \"\"))"
    );
    assert_eq!(
        p("typeof a === 'x' && !b"),
        "(expr (&& (=== (typeof a) \"x\") (! b)))"
    );
}

#[test]
fn asi() {
    assert_eq!(p("a\nb"), "(expr a) (expr b)");
    assert_eq!(
        p("return_ = 1\nfunction f() { return\n1 }"),
        "(expr (= return_ 1)) (function f () (return) (expr 1))"
    );
    assert_eq!(p("a\n++b"), "(expr a) (expr (pre++ b))");
    assert_eq!(
        p("a b"),
        "ERR SyntaxError(\"expected ; but found identifier b\", 1)"
    );
}

#[test]
fn early_errors() {
    assert!(p("let a; let a;").starts_with("ERR SyntaxError(\"redeclaration of a\""));
    assert!(
        p("const a;").starts_with("ERR SyntaxError(\"missing initializer in const declaration\"")
    );
    assert!(p("break;").starts_with("ERR SyntaxError(\"break outside loop or switch\""));
    assert!(p("return 1").starts_with("ERR SyntaxError(\"return outside function\""));
    assert!(p("1 = 2").starts_with("ERR SyntaxError(\"invalid assignment target\""));
    assert!(p("'abc").starts_with("ERR SyntaxError(\"unterminated string\""));
}

#[test]
fn unsupported_is_explicit() {
    assert_eq!(
        p("class A extends B { #x = 1; static m() {} }"),
        "(class A (extends B) (field #x 1) (static method m (function m ())))"
    );
    assert_eq!(p("x = /re/g"), "(expr (= x (regexp \"re\" \"g\")))");
    assert_eq!(
        p("/(/"),
        "ERR SyntaxError(\"Invalid regular expression: Unterminated group\", 1)"
    );
    assert_eq!(
        p("function* g() { yield 1 }"),
        "(function* g () (expr (yield 1)))"
    );
    assert_eq!(p("async function g() {}"), "(async function g ())");
    // Script goal: import declarations are early errors (modules use parse_module).
    assert!(p("import x from 'y'")
        .starts_with("ERR SyntaxError(\"'import' declarations may only appear"));
    assert_eq!(
        p("let {a, b: [c = 1]} = d"),
        "(let ({(a a) (b [(= c 1)])} d))"
    );
    assert_eq!(p("f(...a)"), "(expr (call f (... a)))");
    assert_eq!(
        p("({a = 1})"),
        "ERR SyntaxError(\"invalid shorthand property initializer\", 1)"
    );
    assert_eq!(
        p("[...a, b] = c"),
        "ERR SyntaxError(\"rest element may not have a trailing comma\", 1)"
    );
    assert_eq!(
        p("x: while (1) continue y"),
        "ERR SyntaxError(\"undefined label 'y'\", 1)"
    );
}

#[test]
fn limits_and_garbage() {
    let deep = "(".repeat(5000) + "1" + &")".repeat(5000);
    assert_eq!(p(&deep), "ERR LimitExceeded(\"nesting depth\")");
    let alphabet: Vec<char> = "(){}[];,.=+-*/%!?:<>&|^~'\"`$ \nab1fun".chars().collect();
    let mut x: u32 = 99;
    for _ in 0..3000 {
        let mut s = String::new();
        for _ in 0..30 {
            x = x.wrapping_mul(1103515245).wrapping_add(12345);
            s.push(alphabet[(x >> 16) as usize % alphabet.len()]);
        }
        let _ = parse_script(&s);
    }
    let _ = ParseError::LimitExceeded("x");
}
