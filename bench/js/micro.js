function fib(n) { return n < 2 ? n : fib(n - 1) + fib(n - 2) }
var t = Date.now(); var r = fib(25); var t1 = Date.now() - t;
t = Date.now(); var s = 0; for (var i = 0; i < 3000000; i++) { s += i % 7 } var t2 = Date.now() - t;
t = Date.now(); var a = []; for (var i = 0; i < 200000; i++) a.push({x: i, y: 'v' + i}); var sum = 0; for (var o of a) sum += o.x; var t3 = Date.now() - t;
t = Date.now(); var str = ''; for (var i = 0; i < 20000; i++) str += 'ab'; var t4 = Date.now() - t;
console.log('fib25', t1, 'ms; loop3M', t2, 'ms; objects200k', t3, 'ms; concat20k', t4, 'ms');
