function* g() { yield 1; yield 2; yield 3; yield 4; }
console.log(g().map(x => x * 2).toArray().join(), g().filter(x => x % 2).toArray().join(), g().take(2).toArray().join(), g().drop(3).toArray().join());
console.log(g().flatMap(x => [x, x]).take(5).toArray().join(), g().reduce((a, b) => a + b), g().some(x => x > 3), g().every(x => x > 0), g().find(x => x > 2));
var n = 0; g().forEach(x => n += x); console.log(n, Iterator.from({ next() { return { value: 1, done: false }; } }).take(3).toArray().join());
console.log(Iterator.concat([1, 2], new Set([3])).toArray().join(), typeof Iterator, Iterator.prototype === Object.getPrototypeOf(Object.getPrototypeOf([][Symbol.iterator]())));
try { new Iterator(); } catch (e) { console.log(e.constructor.name); }
class MyIt extends Iterator { next() { return { done: true }; } } console.log(new MyIt() instanceof Iterator, Object.prototype.toString.call(g().map(x => x)));
var closed = 0; var it = { next() { return { value: 1, done: false }; }, return() { closed++; return {}; }, __proto__: Iterator.prototype };
it.take(1).toArray(); var m = it.map(x => x); m.next(); m.return(); console.log(closed);
try { it.map(1); } catch (e) { console.log(e.constructor.name, closed); }
