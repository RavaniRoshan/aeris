var m = new Map([[1, 'a'], [NaN, 'n'], [-0, 'z']]);
console.log(m.get(1), m.get(NaN), m.get(0), m.size, [...m.keys()].join(), Object.is([...m.keys()][2], 0));
var s = new Set([3, 1, 3, 2]); s.delete(1); s.add(4);
console.log([...s].join(), s.has(2), s.size, [...s.union(new Set([9, 3]))].join(), [...s.intersection(new Set([2, 4, 8]))].join(), s.isSubsetOf(new Set([2, 3, 4, 5])));
var it = s.values(); s.add(7); console.log([...it].join());
var log = []; m.forEach((v, k) => { log.push(k + v); if (k === 1) m.set('late', 'L') }); console.log(log.join());
var wm = new WeakMap(), k1 = {}; wm.set(k1, 'v'); console.log(wm.get(k1), wm.has({}), wm.delete(k1), wm.has(k1));
try { wm.set(1, 2) } catch (e) { console.log(e.name) }
var g = Object.groupBy([1, 2, 3, 4], x => x % 2 ? 'odd' : 'even'); console.log(g.odd.join(), g.even.join(), Object.getPrototypeOf(g));
var mg = Map.groupBy([1, 2, 3], x => x > 1); console.log(mg.get(true).join(), mg.get(false).join());
console.log(JSON.stringify({a: [1, {b: 2}], c: 'x'}, null, 2), JSON.stringify({a: 1, b: 2, c: 3}, ['c', 'a']), JSON.stringify({x: 1, y: 2}, (k, v) => k === 'x' ? undefined : v), JSON.stringify(new String('s')), (function () { function D() {} D.prototype.toJSON = function (k) { return 'key:' + k }; return JSON.stringify({d: new D()}) })());
console.log(JSON.parse('{"a":[1,2],"b":{"c":3}}', (k, v) => typeof v === 'number' ? v * 10 : v).b.c, encodeURIComponent('a b&c/ü'), decodeURIComponent('%E2%82%AC'), encodeURI('http://x/a b?q=1#f'), escape('ä b'), unescape('%u00e4%20'));
var wr = new WeakRef(k1); console.log(wr.deref() === k1, typeof Object(1), Object('s').length);
