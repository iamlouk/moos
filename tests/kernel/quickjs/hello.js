// hello-js for the moosk run-js test: exercises the interpreter (recursion,
// JSON, closures) and the shimmed libm (Math.sqrt is the hardware insn,
// Math.pow/exp/sin go through kernel/quickjs/libm.cc).
function fib(n) {
  return n < 2 ? n : fib(n - 1) + fib(n - 2);
}
const square = (x) => x * x;
print("hello from quickjs");
/* recursion depth is capped by the run-js task stack
 * (limits.sched.js_task_stack_kib), so keep the demo shallow;
 * recursion.js proves the cap trips */
print("fib(5)=" + fib(5));
print("square(7)=" + square(7));
print("sqrt(2)=" + Math.sqrt(2));
print("pow(2,10)=" + Math.pow(2, 10));
print("json=" + JSON.stringify({ name: "moosk", ok: true, n: [1, 2, 3] }));
print("exp(1) close=" + (Math.abs(Math.exp(1) - 2.718281828459045) < 1e-12));
print("sin(1) close=" + (Math.abs(Math.sin(1) - 0.8414709848078965) < 1e-12));
print("fmod(10,3)=" + (10 % 3) + " log2(8)=" + Math.log2(8));
