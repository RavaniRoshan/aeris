var o = { a: { b: 1, f() { return this.b; } }, n: null };
console.log(o?.a?.b, o.n?.b, o.n?.b.c.d, o.x?.(), o.a.f?.(), (o.a?.f)(), o.a?.["b"], delete o.n?.x, delete o.a?.b, o.a.b);
var c = 0; null?.[c++]; console.log(c);
function tag(s, ...v) { return JSON.stringify([s, s.raw, v, Object.isFrozen(s)]); }
console.log(tag`a${1}b${2}c`, tag`\unicode and \u{55}`);
function same(s) { return s; } var t1 = []; for (var i = 0; i < 2; i++) t1.push(same`x`); console.log(t1[0] === t1[1]);
console.log(String.raw`a\nb${1}`);
try { eval("a?.b = 1"); } catch (e) { console.log(e.constructor.name); }
try { eval("new a?.b()"); } catch (e) { console.log(e.constructor.name); }
try { eval("`\\unicode`"); } catch (e) { console.log(e.constructor.name); }
var obj = { m: function() { return this === obj; } }; console.log(obj?.m(), obj.m?.());
