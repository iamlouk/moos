// stack-overflow path: JS_SetMaxStackSize must turn runaway recursion into a
// RangeError instead of smashing the 16 KiB kernel task stack
function f() {
  return f() + 1;
}
f();
