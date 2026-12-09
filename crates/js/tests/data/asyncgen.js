var log = [];
async function* g() { log.push("start"); var x = yield 1; log.push("got " + x); try { yield Promise.resolve(2); } finally { log.push("fin"); } return 3; }
var it = g();
it.next("a").then(r => log.push("r1 " + r.value + " " + r.done));
it.next("b").then(r => log.push("r2 " + r.value + " " + r.done));
it.next("c").then(r => log.push("r3 " + r.value + " " + r.done));
it.next("d").then(r => log.push("r4 " + r.value + " " + r.done));
async function main() {
  for await (const v of [Promise.resolve(10), 20]) log.push("fa " + v);
  async function* h() { yield* g(); yield* [7, 8]; }
  for await (const v of h()) { log.push("h " + v); if (v === 7) break; }
  var r = g(); await r.next(); var rr = await r.return(9); log.push("ret " + rr.value + " " + rr.done);
  try { for await (const v of { [Symbol.asyncIterator]() { return { next() { return { value: 1, done: false } }, return() { log.push("closed"); return {}; } } } }) { throw new Error("boom"); } } catch (e) { log.push("caught " + e.message); }
  var o = { async *m() { yield 42; } };
  log.push(Object.prototype.toString.call(o.m()), typeof o.m().next);
  log.push(Object.getPrototypeOf(g).constructor.name);
}
main().then(() => console.log(log.join("\n")), e => console.log("ERR", e));
function outerArgs() { var n = arguments.length; return function() { return arguments.length; }; }
console.log("nested arguments", outerArgs(9)(1, 2));
