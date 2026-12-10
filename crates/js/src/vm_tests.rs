use crate::{run_script, Limits, Outcome};

/// Run and return console output lines joined by '\n', or the error. Every script is also run
/// in GC stress mode (collection every 7 instructions) and must produce identical results.
fn run(src: &str) -> String {
    // Windows text mode: console output lines may end with \r\n; normalize so
    // expected strings (written with \n) compare equal on every platform.
    fn norm(s: String) -> String {
        s.replace("\r\n", "\n")
    }
    let normal = norm(run_once(src, Limits::default()));
    let stress = norm(run_once(
        src,
        Limits {
            gc_interval: Some(7),
            ..Limits::default()
        },
    ));
    assert_eq!(
        normal, stress,
        "GC stress mode changed the result of: {src}"
    );
    normal
}

fn run_once(src: &str, limits: Limits) -> String {
    let r = run_script(src, limits);
    match r.outcome {
        Outcome::Normal => r.output.join("\n"),
        Outcome::Threw(e) => format!("{}|THROW {e}", r.output.join("\n")),
        Outcome::SyntaxError(e) => format!("SYNTAX {e}"),
        Outcome::Unsupported(e) => format!("UNSUPPORTED {e}"),
        Outcome::Terminated(e) => format!("TERMINATED {e}"),
    }
}

#[test]
fn arithmetic_and_coercion() {
    assert_eq!(
        run("console.log(1 + 2 * 3, 7 % 3, 2 ** 10, -7 / 2)"),
        "7 1 1024 -3.5"
    );
    assert_eq!(
        run("console.log('a' + 1, 1 + '2', '3' * '4', true + 1, null + 1, undefined + 1)"),
        "a1 12 12 2 1 NaN"
    );
    assert_eq!(
        run("console.log(0.1 + 0.2, 1 / 0, -1 / 0, 0 / 0)"),
        "0.30000000000000004 Infinity -Infinity NaN"
    );
    assert_eq!(
        run("console.log(5 & 3, 5 | 3, 5 ^ 3, ~5, 1 << 31, -1 >>> 0, -16 >> 2)"),
        "1 7 6 -6 -2147483648 4294967295 -4"
    );
    assert_eq!(
        run("console.log(' 12 ' * 1, '0x1f' - 0, '' - 0, 'abc' - 0, '1e3' * 1)"),
        "12 31 0 NaN 1000"
    );
}

#[test]
fn equality_and_comparison() {
    assert_eq!(
        run("console.log(1 == '1', 1 === '1', null == undefined, null === undefined, NaN == NaN, 'b' > 'a', '10' < '9', 10 < 9, '10' < 9)"),
        "true false true false false true true false false"
    );
    assert_eq!(run("var o = {}; console.log(o == o, o === {}, typeof o, typeof 1, typeof 'x', typeof undefined, typeof null, typeof function(){}, typeof nope)"), "true false object number string undefined object function undefined");
}

#[test]
fn variables_scoping_and_tdz() {
    assert_eq!(
        run("let a = 1; { let a = 2; console.log(a) } console.log(a)"),
        "2\n1"
    );
    assert_eq!(
        run("console.log(v); var v = 3; console.log(v)"),
        "undefined\n3"
    );
    assert_eq!(
        run("try { x; let x = 1 } catch (e) { console.log(e.name + ': ' + e.message) }"),
        "ReferenceError: Cannot access 'x' before initialization"
    );
    assert_eq!(
        run("const c = 1; try { c = 2 } catch (e) { console.log(e.name) } console.log(c)"),
        "TypeError\n1"
    );
    assert_eq!(
        run("try { undefinedVar } catch (e) { console.log(e.message) }"),
        "undefinedVar is not defined"
    );
}

#[test]
fn functions_closures_recursion() {
    assert_eq!(
        run("function fib(n) { return n < 2 ? n : fib(n - 1) + fib(n - 2) } console.log(fib(20))"),
        "6765"
    );
    assert_eq!(run("function counter() { let c = 0; return () => ++c } const f = counter(); f(); f(); console.log(f())"), "3");
    assert_eq!(run("var fs = []; for (let i = 0; i < 3; i++) fs.push(() => i); console.log(fs[0](), fs[1](), fs[2]())"), "0 1 2");
    assert_eq!(
        run("function d(a, b = a * 2) { return a + b } console.log(d(1), d(1, 5), d())"),
        "3 6 NaN"
    );
    assert_eq!(
        run("console.log(hoisted()); function hoisted() { return 'ok' }"),
        "ok"
    );
}

#[test]
fn objects_and_this() {
    assert_eq!(run("const o = { x: 1, get2() { return this.x + 1 }, ['k' + 1]: 5 }; console.log(o.get2(), o.k1, o['x'], o.missing)"), "2 5 1 undefined");
    assert_eq!(run("const o = {a: 1}; o.b = 2; delete o.a; console.log(Object.keys(o).join(','), 'b' in o, 'a' in o, o.hasOwnProperty('b'))"), "b true false true");
    assert_eq!(run("function P(n) { this.n = n } P.prototype.hi = function () { return 'hi ' + this.n }; const p = new P('x'); console.log(p.hi(), p instanceof P, p.constructor === P)"), "hi x true true");
    assert_eq!(
        run("const o = {2: 'b', a: 'x', 1: 'a'}; console.log(Object.keys(o).join())"),
        "1,2,a"
    );
    assert_eq!(
        run("const o = { f: function () { return () => this.v }, v: 7 }; console.log(o.f()())"),
        "7"
    );
}

#[test]
fn arrays() {
    assert_eq!(run("const a = [1, 2, 3]; a.push(4); console.log(a.length, a.join('-'), a.indexOf(3), a.pop(), a.length)"), "4 1-2-3-4 2 4 3");
    assert_eq!(
        run("console.log([1, 2, 3].map(x => x * 2).filter(x => x > 2).join())"),
        "4,6"
    );
    assert_eq!(
        run("console.log([1, 2, 3, 4].reduce((s, x) => s + x, 0), [3, 1, 2].slice(1).join())"),
        "10 1,2"
    );
    assert_eq!(run("const a = []; a[3] = 'x'; console.log(a.length, a[0], String(a)); a.length = 1; console.log(a.length)"), "4 undefined ,,,x\n1");
    assert_eq!(run("let s = 0; [1, 2, 3].forEach(function (x) { s += x }); console.log(s, Array.isArray([]), Array.isArray({}))"), "6 true false");
}

#[test]
fn strings() {
    assert_eq!(run("const s = 'Hello'; console.log(s.length, s[1], s.charCodeAt(0), s.toUpperCase(), s.slice(1, 3), s.indexOf('l'), s.split('l').join('|'))"), "5 e 72 HELLO el 2 He||o");
    assert_eq!(
        run("console.log('\\u{1F600}'.length, '\\uD83D'.length, `a${1 + 1}b`, 'x'.concat('y', 1))"),
        "2 1 a2b xy1"
    );
    assert_eq!(run("console.log(String(123), String(null), String([1, [2, 3]]), String({}), 'abc'.substring(2, 0))"), "123 null 1,2,3 [object Object] ab");
}

#[test]
fn control_flow_and_exceptions() {
    assert_eq!(run("let s = ''; for (let i = 0; i < 5; i++) { if (i === 1) continue; if (i === 4) break; s += i } console.log(s)"), "023");
    assert_eq!(
        run("let i = 0; do { i++ } while (i < 3); while (i < 10) { i += 2 } console.log(i)"),
        "11"
    );
    assert_eq!(run("function f(x) { switch (x) { case 1: return 'one'; case 2: case 3: return 'two-three'; default: return 'other' } } console.log(f(1), f(3), f(9))"), "one two-three other");
    assert_eq!(run("function f() { try { return 'try' } finally { console.log('finally') } } console.log(f())"), "finally\ntry");
    assert_eq!(
        run("try { null.x } catch (e) { console.log(e instanceof TypeError, e.message) }"),
        "true Cannot read properties of null (reading 'x')"
    );
    assert_eq!(run("try { throw {code: 42} } catch (e) { console.log(e.code) } finally { console.log('f') }"), "42\nf");
    assert_eq!(run("for (let i = 0; i < 3; i++) { try { if (i == 1) break } finally { console.log('fin', i) } }"), "fin 0\nfin 1");
    assert_eq!(run("throw new RangeError('bad')"), "|THROW RangeError: bad");
    assert_eq!(
        run("(function () { 'x'() })()"),
        "|THROW TypeError: \"x\" is not a function"
    );
}

#[test]
fn builtins_math_json_number() {
    assert_eq!(run("console.log(Math.max(1, 5, 3), Math.min(), Math.floor(-1.5), Math.abs(-2), Math.sqrt(16), Math.PI > 3)"), "5 Infinity -2 2 4 true");
    assert_eq!(run("console.log(parseInt('42px'), parseInt('ff', 16), parseFloat('3.5e1x'), isNaN('x'), Number('12'), Number(''), (255).toString(16), (3.14159).toFixed(2))"), "42 255 35 true 12 0 ff 3.14");
    assert_eq!(
        run("console.log(JSON.stringify({a: [1, 'x', true, null], b: {c: undefined}}))"),
        "{\"a\":[1,\"x\",true,null],\"b\":{}}"
    );
    let r = run("const r = Math.random(); console.log(r >= 0 && r < 1)");
    assert_eq!(r, "true");
}

#[test]
fn gc_collects_garbage_and_keeps_live_objects() {
    let src = "let keep = {v: 'alive'}; for (let i = 0; i < 200000; i++) { let t = {i: i, next: {i: i}}; } console.log(keep.v, gcStats().collections > 0)";
    let r = run_script(src, Limits::default());
    assert_eq!(r.output.join("\n"), "alive true");
    assert!(r.stats.collections > 0);
    assert!(
        r.stats.peak_objects < 100_000,
        "peak {}",
        r.stats.peak_objects
    );
    // Cycles are collected.
    let r = run_script("for (let i = 0; i < 100000; i++) { let a = {}; let b = {a: a}; a.b = b } console.log('ok')", Limits::default());
    assert_eq!(r.output, vec!["ok"]);
    assert!(r.stats.peak_objects < 100_000);
}

#[test]
fn resource_limits_terminate() {
    let l = Limits {
        max_steps: 100_000,
        ..Limits::default()
    };
    assert_eq!(
        run_script("while (true) {}", l).outcome,
        Outcome::Terminated("execution budget exhausted".into())
    );
    let l = Limits {
        max_heap_objects: 10_000,
        ..Limits::default()
    };
    assert_eq!(
        run_script("const a = []; while (true) a.push({})", l).outcome,
        Outcome::Terminated("heap limit exceeded".into())
    );
    assert_eq!(
        run("function r() { return r() } r()"),
        "|THROW RangeError: Maximum call stack size exceeded"
    );
}

#[test]
fn unsupported_reports() {
    assert_eq!(
        run("let x = 1 +"),
        "SYNTAX unexpected end of input (line 1)"
    );
}

#[test]
fn gc_safety_in_native_callbacks() {
    assert_eq!(
        run("const a = []; for (let i = 0; i < 300; i++) a.push({i}); const b = a.map(o => { for (let j = 0; j < 5; j++) ({x: [j]}); a[o.i] = null; return o.i }); console.log(b.length, b[299], a[5])"),
        "300 299 null"
    );
    assert_eq!(run("const s = [5, 3, 9, 1, 7].map(n => ({n})).sort((x, y) => { ({}); return x.n - y.n }).map(o => o.n).join(); console.log(s)"), "1,3,5,7,9");
    assert_eq!(run("try { [1, 2, 3].forEach(x => { if (x == 2) throw new Error('stop ' + x) }) } catch (e) { console.log(e.message) }"), "stop 2");
    assert_eq!(run("const r = [1, 2, 3, 4].reduce((acc, x) => { acc.push({x}); return acc }, []); console.log(r.length, r[3].x)"), "4 4");
    assert_eq!(run("const o = JSON.parse('{\"a\": [1, {\"b\": \"c\"}], \"d\": null}'); console.log(JSON.stringify(o), JSON.stringify([1, [2]], null, 2).length)"), "{\"a\":[1,{\"b\":\"c\"}],\"d\":null} 22");
    assert_eq!(run("function mk(n) { return n ? {n, next: mk(n - 1)} : null } let l = mk(50); let c = 0; while (l) { c += l.n; l = l.next } console.log(c)"), "1275");
}

#[test]
fn errors_and_misc_semantics() {
    assert_eq!(run("console.log(new Error('x') instanceof Error, Error('y').message, String(new TypeError('t')), new RangeError() instanceof Error)"), "true y TypeError: t true");
    assert_eq!(run("const f = function fact(n) { return n <= 1 ? 1 : n * fact(n - 1) }; console.log(f(5), typeof fact)"), "120 undefined");
    assert_eq!(run("const b = function () { return this.v }.bind({v: 3}); console.log(b(), Math.max.apply(null, [1, 9, 2]), [].concat([1], 2, [3, 4]).length)"), "3 9 4");
    assert_eq!(run("let x = 0; x ||= 5; let y = 1; y &&= 7; let z = null; z ??= 'd'; const o = {}; o.p ??= 1; o.p ??= 2; console.log(x, y, z, o.p)"), "5 7 d 1");
    assert_eq!(
        run("console.log([1, [2, [3]]], {a: {b: {c: {d: 1}}}}, [ , 1], 'q')"),
        "[ 1, [ 2, [ 3 ] ] ] { a: { b: { c: [Object] } } } [ <1 empty item>, 1 ] q"
    );
    assert_eq!(run("console.log((0.5).toFixed(0), (1.005).toFixed(2), (-1.5).toFixed(0), (1e21).toFixed(2), Math.round(-2.5), Math.round(2.5))"), "1 1.00 -2 1e+21 -2 3");
}

#[test]
fn accessors_and_define_property() {
    assert_eq!(
        run("const o = { _v: 1, get v() { return this._v * 10 }, set v(x) { this._v = x } }; o.v = 4; console.log(o.v, Object.keys(o).join())"),
        "40 _v,v"
    );
    assert_eq!(
        run("const o = {}; Object.defineProperty(o, 'x', { value: 5, writable: false, enumerable: false }); o.x = 9; console.log(o.x, Object.keys(o).length, JSON.stringify(Object.getOwnPropertyDescriptor(o, 'x')))"),
        "5 0 {\"value\":5,\"writable\":false,\"enumerable\":false,\"configurable\":false}"
    );
    assert_eq!(
        run("let calls = 0; const p = { get g() { calls++; return 'p' } }; const c = Object.create(p); console.log(c.g, c.g, calls); Object.defineProperty(c, 'h', { get() { return this === c }, configurable: true }); console.log(c.h, 'h' in c)"),
        "p p 2\ntrue true"
    );
    assert_eq!(
        run("const o = { get only() { return 1 } }; o.only = 2; console.log(o.only)"),
        "1"
    );
    assert_eq!(
        run("try { Object.defineProperty(1, 'x', {}) } catch (e) { console.log(e.name) }"),
        "TypeError"
    );
}

#[test]
fn wall_clock_budget_terminates() {
    let l = Limits {
        max_duration: Some(std::time::Duration::from_millis(50)),
        ..Limits::default()
    };
    let t = std::time::Instant::now();
    assert_eq!(
        run_script("for (;;) {}", l).outcome,
        Outcome::Terminated("execution budget exhausted (time limit)".into())
    );
    assert!(t.elapsed().as_millis() < 2000);
}

#[test]
fn strict_scripts_hoist_global_functions() {
    assert_eq!(
        run("'use strict'; console.log(f()); function f() { return 'ok' }"),
        "ok"
    );
    assert_eq!(
        run("'use strict'; try { undeclared = 1 } catch (e) { console.log(e.name) }"),
        "ReferenceError"
    );
}

#[test]
fn primitive_wrappers_and_symbols() {
    assert_eq!(
        run("var s = new String('ab'); console.log(typeof s, s.length, s[1], s + 'c', new Number(4) * 2, typeof new Boolean(false))"),
        "object 2 b abc 8 object"
    );
    assert_eq!(
        run("var a = Symbol('x'), b = Symbol.for('k'); console.log(typeof a, a.toString(), a.description, Symbol.for('k') === b, Symbol.keyFor(b), Symbol.keyFor(a))"),
        "symbol Symbol(x) x true k undefined"
    );
    assert_eq!(
        run("var o = {}; var k = Symbol(); o[k] = 1; console.log(o[k], Object.keys(o).length, Object.getOwnPropertySymbols(o).length)"),
        "1 0 1"
    );
    assert_eq!(
        run("console.log(Number.prototype.toFixed.call(new Number(1.5), 1), new Number(10).toString(2))"),
        "1.5 1010"
    );
}

#[test]
fn array_property_attributes_follow_spec() {
    // Frozen arrays keep their length and reject writes.
    assert_eq!(
        run("'use strict'; var a = Object.freeze([1, 2]); console.log(a.length, a[1], Object.isFrozen(a)); try { a[0] = 9 } catch (e) { console.log(e.name) } try { a.push(3) } catch (e) { console.log(e.name) } console.log(a.length, a[0])"),
        "2 2 true\nTypeError\nTypeError\n2 1"
    );
    // defineProperty on array elements and length.
    assert_eq!(
        run("var a = [1, 2, 3]; Object.defineProperty(a, 1, { writable: false }); a[1] = 7; console.log(a[1], a.length, Object.getOwnPropertyDescriptor(a, 1).writable, Object.keys(a).join())"),
        "2 3 false 0,1,2"
    );
    assert_eq!(
        run("var a = [1, 2, 3]; Object.defineProperty(a, 1, { configurable: false }); a.length = 0; console.log(a.length, a[1]); Object.defineProperty(a, 'length', { writable: false }); a[5] = 1; console.log(a.length, a[5])"),
        "2 2\n2 undefined"
    );
    assert_eq!(
        run("var a = []; Object.defineProperty(a, 3, { get: function () { return 'g' }, enumerable: true }); console.log(a.length, a[3], 3 in a, Object.keys(a).join())"),
        "4 g true 3"
    );
    assert_eq!(
        run("try { Object.defineProperty([], 'length', { value: -1 }) } catch (e) { console.log(e.name) }"),
        "RangeError"
    );
}

#[test]
fn reflect_and_define_property_validation() {
    assert_eq!(
        run("var o = {}; Object.defineProperty(o, 'x', { value: 1 }); console.log(Reflect.defineProperty(o, 'x', { value: 2 }), Reflect.defineProperty(o, 'x', { value: 1 }), Reflect.has(o, 'x'), Reflect.ownKeys(o).join())"),
        "false true true x"
    );
    assert_eq!(
        run("var o = Object.defineProperties({}, { a: { value: 1, enumerable: true }, b: { get: function () { return 2 } } }); console.log(o.a, o.b, Object.keys(o).join(), Object.isSealed(Object.seal(o)))"),
        "1 2 a true"
    );
    assert_eq!(
        run("try { Object.defineProperty({}, 'x', { get: 1 }) } catch (e) { console.log(e.name) } try { Object.defineProperty({}, 'x', { get: function () {}, value: 1 }) } catch (e) { console.log(e.name) }"),
        "TypeError\nTypeError"
    );
    assert_eq!(
        run("console.log(Reflect.apply(Math.max, null, [1, 3, 2]), Reflect.getPrototypeOf([]) === Array.prototype, new EvalError('m').name, URIError.prototype.name)"),
        "3 true EvalError URIError"
    );
}

#[test]
fn destructuring_spread_rest() {
    assert_eq!(
        run("var [a, , b = 3, ...r] = [1, 2, undefined, 4, 5]; let {x, y: {z = 'dz'} = {}, ...o} = {x: 1, p: 2, q: 3}; console.log(a, b, r.join(), x, z, Object.keys(o).join())"),
        "1 3 4,5 1 dz p,q"
    );
    assert_eq!(
        run("function f(a, [b, c] = [2, 3], {d} = {d: 4}, ...rest) { return [a, b, c, d, rest.length, f.length].join() } console.log(f(1), f(1, [5, 6], {d: 7}, 8, 9))"),
        "1,2,3,4,0,1 1,5,6,7,2,1"
    );
    assert_eq!(
        run("let a, b, o = {}; [a, b] = [b, a] = [1, 2]; ({p: o.x, q: o['y'] = 9} = {p: 'px'}); console.log(a, b, o.x, o.y)"),
        "1 2 px 9"
    );
    assert_eq!(
        run("function g() { return [...arguments0] } var arguments0 = 'ab'; console.log(Math.max(...[1, 5], 3), [0, ...'xy', ...[1, , 2]].length, new Array(...[3]).length, ({...{a: 1, b: 2}, b: 3}).b)"),
        "5 6 3 3"
    );
    assert_eq!(
        run("try { let {a} = null } catch (e) { console.log(e.name) } try { let [x] = {} } catch (e) { console.log(e.name) }"),
        "TypeError\nTypeError"
    );
    assert_eq!(
        run("var f = function () {}, g = () => 1, o = { h: function () {} }; let k; k = function () {}; console.log(f.name, g.name, o.h.name, k.name)"),
        "f g h k"
    );
}

#[test]
fn for_in_of_and_labels() {
    assert_eq!(
        run("var out = []; for (const [k, v] of [['a', 1], ['b', 2]]) out.push(k + v); for (let c of 'hi') out.push(c); for (var i in {p: 1, q: 2}) out.push(i); console.log(out.join())"),
        "a1,b2,h,i,p,q"
    );
    assert_eq!(
        run("var log = []; var it = { [Symbol.iterator]() { var n = 0; return { next() { return { value: n++, done: n > 5 } }, return() { log.push('ret'); return {} } } } }; for (var x of it) { if (x == 2) break; log.push(x) } try { for (var y of it) throw 'boom' } catch (e) { log.push(e) } console.log(log.join())"),
        "0,1,ret,ret,boom"
    );
    assert_eq!(
        run("var s = ''; outer: for (var i = 0; i < 3; i++) { for (var j = 0; j < 3; j++) { if (j == 1) continue outer; if (i == 2) break outer; s += i + '' + j } } blk: { s += '!'; break blk; s += '?' } console.log(s)"),
        "0010!"
    );
    assert_eq!(
        run("var fs = []; for (let x of [1, 2, 3]) fs.push(() => x); var o = {a: 1, b: 2}; var seen = []; for (var k in o) { delete o.b; seen.push(k) } console.log(fs.map(f => f()).join(), seen.join())"),
        "1,2,3 a"
    );
    assert_eq!(
        run("function f() { for (var x of [1, 2]) { for (var y of [3]) return x + y } } console.log(f())"),
        "4"
    );
}

#[test]
fn arguments_object_mapped_and_unmapped() {
    let src = String::new()
        + "function f(a, b) { arguments[0] = 9; b = 7; return [a, arguments[1], arguments.length, typeof arguments.callee, Object.prototype.toString.call(arguments)].join() }\n"
        + "function g(a) { 'use strict'; arguments[0] = 9; try { arguments.callee } catch (e) { return a + ' ' + e.name } }\n"
        + "function h() { return (() => arguments[1])() }\n"
        + "function k(a) { delete arguments[0]; arguments[0] = 3; return a }\n"
        + "function m(a) { Object.defineProperty(arguments, '0', {writable: false}); a = 5; return arguments[0] }\n"
        + "function n() { return [...arguments].join('-') }\n"
        + "console.log(f(1, 2, 3), g(1), h(4, 5), k(1), m(1), n(1, 2, 3))";
    assert_eq!(
        run(&src),
        "9,7,3,function,[object Arguments] 1 TypeError 5 1 1 1-2-3"
    );
}

#[test]
fn generators_yield_delegate_return_throw() {
    let src = "function* g(a) { var x = yield a; try { yield x * 2 } finally { console.log('fin') } return 'end' }\nvar it = g(5);\nconsole.log(JSON.stringify([it.next(), it.next(3), it.next(), it.next()]));\nvar it2 = g(1); it2.next(); it2.next(1); console.log(JSON.stringify(it2.return(42)));\nfunction* d() { var r = yield* g(7); yield r; }\nconsole.log([...d()].join());\nvar o = { *m() { yield 1; yield 2 } }; console.log([...o.m()].join(), typeof o.m.prototype, Object.getPrototypeOf(g) === Object.getPrototypeOf(o.m));\nfunction* inf() { var i = 0; while (true) yield i++ } for (var v of inf()) { if (v > 3) break; } console.log(v);\nvar it3 = g(1); try { it3.throw(new Error('t')) } catch (e) { console.log('thrown', e.message) } console.log(JSON.stringify(it3.next()));\ntry { new g() } catch (e) { console.log(e.name) }\nfunction* fib() { let [a, b] = [0, 1]; for (;;) { yield a; [a, b] = [b, a + b]; } }\nvar out = []; for (const f of fib()) { if (f > 50) break; out.push(f) } console.log(out.join());\n";
    assert_eq!(
        run(src),
        "fin\n[{\"value\":5,\"done\":false},{\"value\":6,\"done\":false},{\"value\":\"end\",\"done\":true},{\"done\":true}]\nfin\n{\"value\":42,\"done\":true}\nfin\n7,NaN,end\n1,2 object true\n4\nthrown t\n{\"done\":true}\nTypeError\n0,1,1,2,3,5,8,13,21,34"
    );
}

#[test]
fn promises_and_job_queue() {
    assert_eq!(
        run("var log = [];\nPromise.resolve(1).then(v => log.push('a' + v));\nnew Promise((res, rej) => rej(new Error('x'))).catch(e => log.push('c' + e.message)).finally(() => log.push('f'));\nPromise.all([1, Promise.resolve(2), {then(r) { r(3) }}]).then(v => log.push('all' + v.join()));\nPromise.allSettled([Promise.reject(1), 2]).then(v => log.push(JSON.stringify(v)));\nPromise.any([Promise.reject(1), Promise.reject(2)]).catch(e => log.push(e.constructor.name + e.errors.join()));\nPromise.race([new Promise(()=>{}), Promise.resolve('r')]).then(v => log.push('race' + v));\nlog.push('sync');\nfunction later(n, f) { n ? Promise.resolve().then(() => later(n - 1, f)) : f() } later(20, () => console.log(log.join(\" | \")));\n"),
        "sync | a1 | cx | f | [{\"status\":\"rejected\",\"reason\":1},{\"status\":\"fulfilled\",\"value\":2}] | AggregateError1,2 | racer | all1,2,3"
    );
}

#[test]
fn async_functions_await() {
    assert_eq!(
        run("var log = [];\nasync function f(x) { log.push('start'); var a = await x; log.push('got ' + a); var b = await Promise.resolve(a + 1); return b * 2 }\nf(1).then(v => log.push('result ' + v));\nlog.push('sync');\nasync function g() { try { await Promise.reject(new Error('boom')) } catch (e) { return 'caught ' + e.message } }\ng().then(v => log.push(v));\nconst h = async (a = (() => { throw 'param' })()) => 1;\nh().catch(e => log.push('param rejected ' + e));\nvar o = { async m() { return this === o } }; o.m().then(v => log.push('method ' + v));\nasync function seq() { var s = 0; for (var i of [1, 2, 3]) s += await i; return s } seq().then(v => log.push('seq ' + v));\nvar async = function (x) { return 'call ' + x }; log.push(async(5));\nfunction later(n, f) { n ? Promise.resolve().then(() => later(n - 1, f)) : f() } later(30, () => console.log(log.join(' | ')));\n"),
        "start | sync | call 5 | got 1 | param rejected param | method true | caught boom | result 4 | seq 6"
    );
    assert_eq!(
        run("async function f() { var await = 1 }"),
        "SYNTAX 'await' is not a valid identifier in async functions (line 1)"
    );
    assert_eq!(
        run("var v\\u0061r = 1; console.log(var\\u0031 = 2, v\\u0061r)"),
        "SYNTAX keywords cannot contain escape sequences (line 1)"
    );
    assert_eq!(
        run("var \\u{1d4b3} = 3, a\\u0301 = 4; console.log(\\u{1d4b3} + a\\u0301)"),
        "7"
    );
}

#[test]
fn classes_fields_private_super() {
    assert_eq!(
        run("class A {\n  #secret = 42; x = 1; static count = 0; static #inst = 'si';\n  constructor(v) { this.v = v; A.count++; }\n  get secret() { return this.#secret } set secret(s) { this.#secret = s }\n  #priv() { return 'p' + this.v } callPriv() { return this.#priv() }\n  static make() { return new this(9) } static get inst() { return A.#inst }\n  static { this.block = 'ran ' + this.count }\n  has(o) { return #secret in o }\n  ['comp' + 'uted']() { return 'c' }\n  *gen() { yield this.v }\n}\nclass B extends A {\n  y = this.x + 1;\n  constructor() { super(5); this.z = super.callPriv() }\n  callPriv() { return 'B:' + super.callPriv() }\n  static make() { return 'B' + super.make().v }\n}\nvar a = new A(3), b = new B();\nconsole.log(a.secret, (a.secret = 7, a.secret), a.callPriv(), A.make().v, A.inst, A.block, a.has(a), a.has({}), a.computed(), [...a.gen()].join());\nconsole.log(b.v, b.x, b.y, b.z, b.callPriv(), B.make(), A.count, b instanceof A, Object.getPrototypeOf(B) === A, typeof A, A.name, B.name);\ntry { A() } catch (e) { console.log(e.name, e.message) }\nclass C extends B { constructor() { var f = () => super(); f(); } } console.log(new C().y);\nclass D extends A { constructor() { } } try { new D() } catch (e) { console.log(e.name) }\nvar E = class Q { static n = Q.name }, E2 = class {}; console.log(E.n, E2.name, (class {}).name, Object.keys(a).join());\nclass F extends Array {} var f = new F(); f.push(1, 2); console.log(f.length, f instanceof F, Array.isArray(f));\nclass G { static #x = 1; static check(o) { try { return o.#x } catch (e) { return e.name } } } console.log(G.check(G), G.check({}));\nvar o = { __proto__: { hi() { return 'proto hi' } }, hi() { return 'own ' + super.hi() } }; console.log(o.hi());\nclass H { constructor() { return {custom: 1} } } console.log(new H().custom);\nclass I extends Object { m() { return new.target } constructor() { super(); this.nt = new.target === I } } console.log(new I().nt);\n"),
        "42 7 p3 9 si ran 0 true false c 3\n5 1 2 p5 B:p5 B5 4 true true function A B\nTypeError Class constructor A cannot be invoked without 'new'\n2\nReferenceError\nQ E2  x,v\n2 true true\n1 TypeError\nown proto hi\n1\ntrue"
    );
    assert_eq!(
        run("class A { m() { this.#nope } }"),
        "SYNTAX reference to undeclared private name #nope (line 1)"
    );
    assert_eq!(
        run("class A { constructor() { super() } }"),
        "SYNTAX 'super' call is only valid in derived class constructors (line 1)"
    );
}

#[test]
fn regexp_engine_and_string_methods() {
    assert_eq!(
        run(r#"var m = /(\d+)-(?<w>[a-z]+)/.exec('x 12-ab y');
console.log(m[0], m[1], m.groups.w, m.index);
console.log('aBc'.replace(/b/i, '[$&]'), 'a1b22c'.split(/\d+/).join('|'), 'abcabc'.replace(/b/g, (x, i) => i), 'xyz'.search(/z/));
console.log([...'a1b2'.matchAll(/\d/g)].map(x => x[0] + x.index).join(), 'aaa'.match(/a/g).length, /^\w+$/.test('hello_1'), /a.c/s.test('a\nc'));
console.log(/(?<=\$)\d+/.exec('cost $42')[0], /(?<!\$)\b\d+/.exec('cost $42 or 17')[0], /(a)|(b)/.exec('b')[1], /(\w)\1/.exec('hello')[0]);
console.log(/x*/g[Symbol.replace]('abc', '-'), 'abc'.replace(/(?:)/g, '-'), /[^]/.test('\n'), /\u{1F600}/u.test('😀'), /^.$/u.test('😀'), /^.$/.test('😀'));
var re = /o/g; re.test('foo'); console.log(re.lastIndex, String(re), re.flags, re.source, new RegExp('a/b', 'gi').toString());
console.log('2020-12-31'.replace(/(?<y>\d+)-(?<m>\d+)-(?<d>\d+)/, '$<d>/$<m>/$<y>'), /a{2,3}/.exec('caaaat')[0], /a{2,3}?/.exec('caaaat')[0], /(a|ab)(c|bcd)(d*)/.exec('abcd').join());
console.log(/(z)((a+)?(b+)?(c))*/.exec('zaacbbbcac').join(), 'Straße'.match(/STRASSE/i), /\u212a/i.test('k'), /\u212a/iu.test('k'));
try { new RegExp('(') } catch (e) { console.log(e.name) }
"#),
        r#"12-ab 12 ab 2
a[B]c a|b|c a1ca4c 2
11,23 3 true true
42 17 undefined ll
-a-b-c- -a-b-c- true true true false
2 /o/g g o /a\/b/gi
31/12/2020 aaa aa abcd,a,bcd,
zaacbbbcac,z,ac,a,,c null false true
SyntaxError"#
    );
    // Single-character repeats over long inputs stay linear (no budget exhaustion).
    assert_eq!(
        run(
            r#"var s = 'x'.repeat(200000); console.log(/^\D+$/.test(s), /^(?:x)+$/.test(s.slice(0, 2000)))"#
        ),
        "true true"
    );
}

#[test]
fn keyed_collections_json_uri() {
    let src = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/collections.js"
    ))
    .unwrap();
    let expected = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/collections.out"
    ))
    .unwrap();
    assert_eq!(run(&src), expected.trim_end());
}

#[test]
fn weak_collections_are_ephemerons() {
    let mut vm = crate::vm::Vm::new(Limits::default());
    let o = crate::eval_in(
        &mut vm,
        "var wm = new WeakMap(); var keep = {}; wm.set(keep, {v: 1}); (function () { for (var i = 0; i < 100; i++) wm.set({}, {big: i}) })();
         var log = []; var fr = new FinalizationRegistry(h => log.push(h)); (function () { fr.register({}, 'gone') })();
         var wr = new WeakRef(keep); var dead = new WeakRef({});",
    );
    assert_eq!(o, Outcome::Normal);
    vm.clear_kept_objects();
    vm.collect_garbage();
    let o = crate::eval_in(
        &mut vm,
        "if (!wm.has(keep) || wm.get(keep).v !== 1) throw 'kept entry lost';
         if (wr.deref() !== keep) throw 'live WeakRef cleared';
         if (dead.deref() !== undefined) throw 'dead WeakRef kept';
",
    );
    assert_eq!(o, Outcome::Normal);
    // The cleanup job queued by the collection ran during the previous script's job drain.
    let o = crate::eval_in(
        &mut vm,
        "if (log.join() !== 'gone') throw 'cleanup not run: ' + log.join()",
    );
    assert_eq!(o, Outcome::Normal);
    // Dead WeakMap entries are dropped: only the live key remains.
    let live_entries: usize = (0..1)
        .map(|_| {
            let wm = vm.get_own_global("wm");
            match wm {
                crate::vm::Value::Obj(w) => match &vm.heap.get(w).kind {
                    crate::vm::Kind::WeakColl(d, _) => d.objs.len(),
                    _ => 99,
                },
                _ => 99,
            }
        })
        .sum();
    assert_eq!(live_entries, 1);
}

#[test]
fn date_arithmetic_parse_format() {
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/date.js"))
        .unwrap();
    let out = run(&src);
    // Only the time-zone-independent, clock-independent lines are compared (UTC realm).
    let expected =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/date.out"))
            .unwrap();
    assert_eq!(out, expected.trim_end());
}

#[test]
fn global_lexical_environment_is_shared_across_scripts() {
    let mut vm = crate::vm::Vm::new(Limits::default());
    assert_eq!(
        crate::eval_in(
            &mut vm,
            "let a = 1; const b = 2; class C {} var v = 3; function f() { return a + b }"
        ),
        Outcome::Normal
    );
    assert_eq!(
        crate::eval_in(
            &mut vm,
            "if (f() !== 3 || typeof C !== 'function') throw 'bad'; a = 5; undefinedName"
        ),
        Outcome::Threw("ReferenceError: undefinedName is not defined".into())
    );
    assert_eq!(
        crate::eval_in(
            &mut vm,
            "if (a !== 5 || f() !== 7) throw 'shared binding lost'"
        ),
        Outcome::Normal
    );
    assert!(
        matches!(crate::eval_in(&mut vm, "let a = 9"), Outcome::Threw(e) if e.starts_with("SyntaxError"))
    );
    assert!(
        matches!(crate::eval_in(&mut vm, "var b"), Outcome::Threw(e) if e.starts_with("SyntaxError"))
    );
    assert!(
        matches!(crate::eval_in(&mut vm, "b = 1"), Outcome::Threw(e) if e.starts_with("TypeError"))
    );
}

#[test]
fn eval_direct_indirect_and_function_constructor() {
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/eval.js"))
        .unwrap();
    let expected =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/eval.out"))
            .unwrap();
    assert_eq!(run(&src), expected.trim_end());
}

#[test]
fn typed_arrays_buffers_dataview() {
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/typed.js"))
        .unwrap();
    let expected =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/typed.out"))
            .unwrap();
    assert_eq!(run(&src), expected.trim_end());
    assert_eq!(
        run("try { new Uint8Array({length: 2 ** 53}) } catch (e) { console.log(e.name) }"),
        "RangeError"
    );
}

#[test]
fn proxy_traps_and_invariants() {
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/proxy.js"))
        .unwrap();
    let expected =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/proxy.out"))
            .unwrap();
    assert_eq!(run(&src), expected.trim_end());
}

#[test]
fn bigint_semantics_and_typed_arrays() {
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/bigint.js"))
        .unwrap();
    let expected = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/bigint.out"
    ))
    .unwrap();
    assert_eq!(run(&src), expected.trim_end());
}

#[test]
fn async_generators_and_for_await() {
    let src = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/asyncgen.js"
    ))
    .unwrap();
    let expected = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/asyncgen.out"
    ))
    .unwrap();
    assert_eq!(run(&src), expected.trim_end());
}

#[test]
fn optional_chaining_and_tagged_templates() {
    let src = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/optchain.js"
    ))
    .unwrap();
    let expected = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/optchain.out"
    ))
    .unwrap();
    assert_eq!(run(&src), expected.trim_end());
}

#[test]
fn iterator_helpers() {
    let src = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/iterhelpers.js"
    ))
    .unwrap();
    let expected = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/iterhelpers.out"
    ))
    .unwrap();
    assert_eq!(run(&src), expected.trim_end());
}

#[test]
fn regexp_property_escapes() {
    assert_eq!(
        run(
            r#"console.log(/\p{Lu}+/u.exec("abcDEFg")[0], /\p{Script=Greek}/u.test("α"), /[^\P{L}]/u.test("1"), /\P{Any}/u.test("x"), /\p{space}/u.test("\u3000"))"#
        ),
        "DEF true false false true"
    );
    assert_eq!(
        run(
            r#"var r = []; for (var p of ["\\p{lu}", "\\p{Script}", "\\p{RGI_Emoji}", "\\p{Block=Basic_Latin}"]) { try { new RegExp(p, "u"); r.push("ok"); } catch (e) { r.push(e.name); } } console.log(r.join(), /\p{L}/.test("p{L}"))"#
        ),
        "SyntaxError,SyntaxError,SyntaxError,SyntaxError true"
    );
}

#[test]
fn slash_after_block_statement_is_regexp() {
    assert_eq!(
        run("function f() {}\n/a/.test('a');\nif (1) {} /c/g;\nvar o = {} / 2;\nconsole.log(isNaN(o), typeof eval('function g(){}\\n/x/'))"),
        "true object"
    );
}

#[test]
fn string_length_limit_checked_before_allocation() {
    let limits = Limits {
        max_string_len: 1 << 14,
        ..Limits::default()
    };
    // Each operand is under the limit, the result is not: RangeError, no huge allocation.
    let out = run_once(
        "var s = 'x'.repeat(1 << 13); var r = []; \
         for (var f of [() => s + s + 'y', () => s.concat(s, 'y'), () => [s, s, 'y'].join(''), \
                        () => (s + s.slice(1)).replace(/x/g, 'yy')]) \
         { try { f(); r.push('ok'); } catch (e) { r.push(e.name); } } console.log(r.join())",
        limits,
    );
    assert_eq!(out, "RangeError,RangeError,RangeError,RangeError");
}

#[test]
fn regexp_v_flag_modifiers_and_escape() {
    assert_eq!(
        run(
            r#"console.log(/[\p{L}--[a-z]]/v.test("a"), /[\p{L}--[a-z]]/v.test("A"), /[[a-z]&&[aeiou]]+/v.exec("xyzaeb")[0], /^[\q{abc|d}x]$/v.test("abc"), /[\q{ab|c}]/v.exec("abc")[0])"#
        ),
        "false true ae true ab"
    );
    assert_eq!(
        run(
            r#"var r = []; for (var p of ["[a&&&b]", "[a-z&&b]", "[^\\q{ab}]", "[(]", "[a--]"]) { try { new RegExp(p, "v"); r.push("ok"); } catch (e) { r.push(e.name); } } console.log(r.join())"#
        ),
        "SyntaxError,SyntaxError,SyntaxError,SyntaxError,SyntaxError"
    );
    assert_eq!(
        run(
            r#"console.log(/a(?i:b)c/.test("aBc"), /a(?i:b)c/.test("aBC"), /(?-i:a)b/i.test("aB"), /(?-i:a)b/i.test("AB"), /(?m:^b)/.test("a\nb"), /(?s:.)/.test("\n"))"#
        ),
        "true false true false true true"
    );
    assert_eq!(
        run(
            r#"var r = []; for (var p of ["(?ii:a)", "(?-:a)", "(?i-i:a)", "(?i)a"]) { try { new RegExp(p); r.push("ok"); } catch (e) { r.push(e.name); } } console.log(r.join(), RegExp.escape("1.5 $x"), RegExp.escape("a-b"))"#
        ),
        "SyntaxError,SyntaxError,SyntaxError,SyntaxError \\x31\\.5\\x20\\$x \\x61\\x2db"
    );
}

struct MemModules(std::collections::HashMap<String, String>);
impl crate::modules::ModuleHost for MemModules {
    fn resolve(&mut self, _referrer: &str, specifier: &str) -> Result<String, String> {
        Ok(specifier.trim_start_matches("./").to_string())
    }
    fn load(&mut self, url: &str) -> Result<String, String> {
        self.0.get(url).cloned().ok_or_else(|| "not found".into())
    }
}

fn run_mod(main: &str, files: &[(&str, &str)]) -> (Vec<String>, crate::Outcome) {
    let host = MemModules(
        files
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect(),
    );
    let r = crate::run_module_with(
        "",
        "main.js",
        main,
        Limits::default(),
        &|_| {},
        Box::new(host),
    );
    (r.output, r.outcome)
}

#[test]
fn modules_imports_exports_namespaces_and_live_bindings() {
    let files = [
        ("a.js", "export let count = 0; export function inc() { count++; } export default function () { return 'anon'; } export const k = 'K';"),
        ("b.js", "export * from './a.js'; export { k as renamed } from './a.js'; export * as aNs from './a.js';"),
        ("cyc1.js", "import { two } from './cyc2.js'; export function one() { return 'one+' + two(); }"),
        ("cyc2.js", "import { one } from './cyc1.js'; export function two() { return 'two'; } export const early = typeof one;"),
    ];
    let main = "import def, { count, inc } from './a.js'; import * as ns from './b.js'; import { renamed, aNs } from './b.js';\
        import { one } from './cyc1.js'; import { early } from './cyc2.js';\
        console.log(count); inc(); console.log(count, ns.count, def(), def.name, renamed, aNs.k);\
        console.log(Object.keys(ns).join(), ns[Symbol.toStringTag], Object.isExtensible(ns), 'default' in ns);\
        console.log(one(), early, import.meta.url);\
        try { count = 5; } catch (e) { console.log(e.name); }\
        const m = await import('./a.js'); console.log(m === aNs, m.k);";
    let (out, o) = run_mod(main, &files);
    assert_eq!(o, crate::Outcome::Normal, "{out:?}");
    assert_eq!(
        out,
        vec![
            "0",
            "1 1 anon default K K",
            "aNs,count,inc,k,renamed Module false false",
            "one+two function main.js",
            "TypeError",
            "true K",
        ]
    );
    // Link errors and early errors.
    let (_, o) = run_mod("import { nope } from './a.js';", &files);
    assert!(
        matches!(&o, crate::Outcome::Threw(e) if e.starts_with("SyntaxError")),
        "{o:?}"
    );
    let (_, o) = run_mod("export { x };", &files);
    assert!(matches!(o, crate::Outcome::SyntaxError(_)), "{o:?}");
    let (_, o) = run_mod("export const a = 1; export { a };", &files);
    assert!(matches!(o, crate::Outcome::SyntaxError(_)), "{o:?}");
    // Top-level await orders evaluation.
    let (out, _) = run_mod(
        "import { v } from './t.js'; console.log(v);",
        &[("t.js", "export let v = 1; await Promise.resolve(); v = 2;")],
    );
    assert_eq!(out, vec!["2"]);
}
