// deep recursion: only fits because run-js spawns its task with the
// limits.sched.js_task_stack_kib stack (512 KiB), not the default 16 KiB
// task stack — on the default stack this depth trips the RangeError
function sum(n) {
  return n === 0 ? 0 : n + sum(n - 1);
}
print("sum(100)=" + sum(100));
