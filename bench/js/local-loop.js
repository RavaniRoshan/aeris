function f() { var s = 0; for (var i = 0; i < 3000000; i++) { s += i % 7 } return s }
console.log(f());
