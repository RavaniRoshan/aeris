var x = 'global';
function f(a) { var x = 'local'; return [eval('x'), eval('a + 1'), (0, eval)('x'), eval('var y = 7; y'), typeof y, eval('arguments.length')] }
console.log(f(1).join());
function g() { eval('var z = 3'); return z + (function () { return z })() }
console.log(g(), eval('1; if (true) {}'), eval('2; var q = 1;'), eval('let w = 5; w'), typeof w);
console.log(new Function('a', 'b', 'return a + b')(2, 3), Function('return this')() === globalThis, Function('return typeof x')());
var gf = Object.getPrototypeOf(function* () {}).constructor; console.log([...gf('yield 1; yield 2')()].join());
try { new Function('a) { return 1 }; (function(', '') } catch (e) { console.log(e.name) }
try { eval('let') } catch (e) { console.log('E', e.name) }
'use strict';
class A { #p = 1; m() { return eval('this.#p') } } console.log(new A().m());
var o = { m() { return eval('super.toString === Object.prototype.toString') } }; console.log(o.m());
