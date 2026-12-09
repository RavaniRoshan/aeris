var a = new Uint8Array([1, 2, 300, -1]); console.log(a.join(), a.length, a[2], a[9], Object.keys(a).join(), a instanceof Uint8Array);
var f = new Float32Array(2); f[0] = 1.1; console.log(f[0], new Float64Array(new ArrayBuffer(16), 8).length, Uint8Array.BYTES_PER_ELEMENT);
var c = new Uint8ClampedArray([300, -5, 1.5, 2.5]); console.log(c.join());
var b = new ArrayBuffer(8); var dv = new DataView(b); dv.setUint16(0, 0x1234); console.log(dv.getUint8(0), dv.getUint16(0, true), new Uint32Array(b)[0]);
var i16 = Int16Array.from([1, 2, 3], x => x * 10); console.log(i16.map(x => x + 1).join(), i16.filter(x => x > 10).join(), [...i16.subarray(1)].join(), i16.slice(-1)[0]);
var r = new ArrayBuffer(4, {maxByteLength: 16}); var t = new Uint8Array(r); r.resize(8); console.log(t.length, r.resizable, r.byteLength);
var tb = b.transfer(); try { dv.byteLength } catch (e) { console.log(b.detached, b.byteLength, tb.byteLength, e.name) }
