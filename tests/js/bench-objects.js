// Local micro-benchmark: allocation-heavy loop with a growing retained list (GC pressure).
const keep = [];
let sum = 0;
for (let i = 0; i < 300000; i++) {
  const o = { i: i, tag: 'n' + (i % 10), next: { v: i * 2 } };
  sum += o.next.v;
  if (i % 100 === 0) keep.push(o);
}
console.log(sum, keep.length, gcStats().collections > 0);
