console.log(1n + 2n, typeof 1n, 2n ** 64n, -7n / 2n, -7n % 2n, 0x10n, 0b101n, 0o17n);
console.log(1n == 1, 1n === 1, 2n > 1, "10" == 10n, 1n < 1.5, BigInt(42), BigInt("0x1f"), BigInt.asUintN(8, -1n), BigInt.asIntN(8, 255n));
var x = 5n; x++; console.log(x, -x, ~x, x << 3n, -9n >> 1n, 5n & 3n, -5n | 2n, 5n ^ -1n);
try { 1n + 1; } catch (e) { console.log(e.constructor.name, e.message); }
try { new BigInt(1); } catch (e) { console.log(e.constructor.name); }
try { BigInt(1.5); } catch (e) { console.log(e.constructor.name); }
try { +1n; } catch (e) { console.log(e.constructor.name); }
console.log(String(123n), `${-5n}`, (255n).toString(16), Number(2n**53n + 1n), Object(1n) instanceof BigInt, [1n, 2n].includes(2n), new Map([[1n, "a"]]).get(1n));
console.log(JSON.stringify({a: 1}), (() => { try { JSON.stringify(1n) } catch (e) { return e.constructor.name } })());
console.log(10n > 9, 10n < "11", 0n ? "t" : "f", !0n, 123456789012345678901234567890n * 98765432109876543210n);
var a = new BigInt64Array([1n, -2n, 2n**63n]); console.log(a[0], a[1], a[2], a.length, a.BYTES_PER_ELEMENT);
var u = new BigUint64Array(a.buffer); console.log(u[1], u.join(), [...u.toSorted()].join());
var d = new DataView(new ArrayBuffer(8)); d.setBigInt64(0, -1n); console.log(d.getBigUint64(0), d.getBigInt64(0, true));
try { new BigInt64Array([1]); } catch (e) { console.log(e.constructor.name); }
try { new Int8Array(new BigInt64Array(1)); } catch (e) { console.log(e.constructor.name); }
a.fill(7n); console.log(a.includes(7n), a.indexOf(7n), a.map(x => x * 2n).join());
