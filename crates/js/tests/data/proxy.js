var log = [];
var target = { a: 1 };
var p = new Proxy(target, {
  get: function (t, k, r) { log.push("get " + String(k)); return k === "b" ? 42 : t[k]; },
  has: function (t, k) { log.push("has " + k); return k in t; },
  set: function (t, k, v) { log.push("set " + k); t[k] = v * 2; return true; },
  deleteProperty: function (t, k) { log.push("delete " + k); return delete t[k]; },
  ownKeys: function (t) { log.push("ownKeys"); return Reflect.ownKeys(t); },
  getOwnPropertyDescriptor: function (t, k) { log.push("gopd " + k); return Object.getOwnPropertyDescriptor(t, k); }
});
console.log(p.a, p.b, "a" in p, "z" in p);
p.c = 5;
console.log(target.c);
console.log(delete p.c, target.c);
console.log(Object.keys(p).join());
console.log(JSON.stringify(p));
console.log(log.join("|"));
var f = new Proxy(function (x) { return x + 1; }, {
  apply: function (t, th, args) { return t(args[0]) * 10; },
  construct: function (t, args, nt) { return { made: args[0] }; }
});
console.log(typeof f, f(1), new f(7).made);
var r = Proxy.revocable({}, {});
r.revoke();
try { r.proxy.x; } catch (e) { console.log(e instanceof TypeError); }
console.log(typeof Proxy, Proxy.length, Proxy.prototype === undefined);
try { Proxy({}, {}); } catch (e) { console.log("call", e instanceof TypeError); }
var frozen = Object.freeze({ k: 1 });
var bad = new Proxy(frozen, { get: function () { return 2; } });
try { bad.k; } catch (e) { console.log("invariant", e instanceof TypeError); }
console.log(Array.isArray(new Proxy([], {})), Object.prototype.toString.call(new Proxy([], {})));
var proto = new Proxy({}, { get: function (t, k, r) { return "inherited " + String(k); } });
var child = Object.create(proto);
console.log(child.foo);
for (var k in new Proxy({ x: 1, y: 2 }, {})) console.log("key", k);
console.log(Object.isFrozen(new Proxy(frozen, {})), Reflect.has(p, "a"));
