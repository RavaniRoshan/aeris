// Local micro-benchmark (not a compatibility or performance claim). Recursion + arithmetic.
function fib(n) { return n < 2 ? n : fib(n - 1) + fib(n - 2) }
console.log(fib(25));
