# wasm/arch/arm64 — AArch64 JIT backend: registers & internal ABI

`jit.c` here implements the arch-independent `wja_*` emit interface
(`wasm/jit.h`). This file documents the backend's physical register
selection and the internal calling convention the generated code relies
on. It is the contract between `wasm/jit.c` (shared compiler), this
backend, and the runtime helpers in `wasm/jit.c` / `wasm/interp.c`.

## Physical register map

| Abstract id(s)     | Physical       | Role                                        |
|--------------------|----------------|---------------------------------------------|
| `WJ_ROP0..4`       | `x9..x13`      | top-k operand cache (k = 5)                |
| `WJ_RLOC0..4`      | `x19..x23`     | pinned locals (first 5 wasm locals)         |
| `WJ_RFB`           | `x28`          | frame base (wasm slot pool `t->fb`)         |
| `WJ_RT`            | `x27`          | `wctx *t`                                   |
| `WJ_RMEM`          | `x24`          | guest linear-memory base (`t->mem`)         |
| `WJ_RMEMB`         | `x25` (32-bit) | guest memory size in bytes (`t->mem_bytes`) |
| `WJ_RS0..3`        | `x0, x1, x2, x8` | scratch (addressing, bounds sums, args) |
| —                  | `x16`          | helper/call target register (`blr x16`)     |
| `WJ_V0..3`         | `v0..v3`       | fp scratch (never live across slots)         |

Rationale:

- **Operand cache x9..x13** are caller-saved in the AAPCS64 sense, but
  the generated code owns the whole function: it never makes a call
  while a cached operand is live without flushing first (the cache is
  dropped at every label, call, and helper site — `flush_clear`).
  Using callee-saved registers for the cache would force save/restore
  around every helper call for no benefit.
- **Pinned locals x19..x23** are *callee-saved*: they stay live across
  the helper calls that complex ops make (tables, conversions, globals,
  memory.grow...). The prologue saves them exactly because of this.
- **fb/t/mem/membytes (x28, x27, x24, x25)** hold engine state that is
  true for the whole function body; `mem`/`mem_bytes` are reloaded
  after any call that may grow memory (`wja_reload_mem`).
- **Scratch x0..x2, x8** double as the C argument registers when
  calling helpers, which is why the shared compiler passes `t` in x0
  and immediate slot fields in x1..x6 (`wj_slotop` protocol below).
- **fp values never sit in the int cache and never stay in fp regs
  across slots**: fp operands travel through wasm frame slots
  (`fb`-relative), are pulled into `v0..v3` transiently for one inline
  fp op, then stored back. fp constants ride the int path as raw bits
  (`f32.const` = i32 const).

## Generated function frame (internal ABI)

A compiled wasm function is a C-callable function with the prototype

```c
void jit_fn(uint64_t *fb, wctx *t);   /* x0 = t->fb, x1 = t */
```

entered by `wj_run` (which loads `cb->jit->code` and tail-calls it).
Prologue/epilogue (fixed, pair-encoded via `a64_pair`):

```
stp x29, x30, [sp, #-96]!      ; +0/+8   return address + caller fp
stp x19, x20, [sp, #16]        ; +16..+80: 5 callee-saved pairs
stp x21, x22, [sp, #32]        ;   (x19..x28 = locals + engine regs)
stp x23, x24, [sp, #48]
stp x25, x26, [sp, #64]
stp x27, x28, [sp, #80]
mov x28, x0                    ; fb
mov x27, x1                    ; t
ldr x24, [x27, #8]             ; mem
ldr w25, [x27, #16]            ; mem_bytes
```

The epilogue (`wja_epilogue_ret` / shared unwind epilogue) restores the
five pairs, then `ldp x29, x30, [sp], #96; ret`. Two exits exist:

- **normal return**: before the epilogue, `wasm_ret_move(t, nresults)`
  is called (x0 = t, w1 = n): it moves the top-n operand slots to the
  caller's `ret_sp`, restores `t->fb`/`t->sp`, and pops the wasm frame.
  The `ret` then lands back in `wj_run`'s caller (`op_jit_enter`),
  which GOes `fr->ret_pc` (or the trap/finish slot).
- **unwind epilogue** (label `c->unwind`, emitted once per function):
  plain restore + `ret`. Reached by every trap stub and stop check;
  the *caller* inspects `t->trap` / `t->stop` afterwards.

The frame uses **no dynamic sp adjustment**: 96 bytes, no locals on the
C stack — wasm locals and operands live in the slot pool at `fb`.
Nested wasm→wasm calls run as nested C calls (`wj_call`), so each live
jit frame costs 96 bytes of host stack.

## Helper-call protocol (shared compiler ↔ engine)

Calls from generated code to C helpers (`wj_slotop`, `wj_call`,
`wj_trap`, `wasm_ret_move`, `wasm_br_move`...) use the AAPCS64 rules:
args in x0..x7 (`x16` holds the target, `blr x16`), all cached operands
flushed and the cache cleared beforehand, `x27/x28/x24/x25` preserved
by the callee as normal callee-saved regs, `mem`/`mem_bytes` reloaded
after calls that may touch memory, and a **stop check** (`trap`/`stop`
load + `cbnz unwind`) emitted after calls that can trap or end the
guest.

`wj_slotop(t, fn, a, b, c, d, aux)` runs one interpreter slot handler
with a fake `wslot`; the handler's `GO(next)` lands on `op_wj_resume`,
whose plain return comes back to the generated code.

## Trap stubs

Per-site: `mov x0, t; mov w1, code; ldr x16, =wj_trap; blr x16;
b <unwind label>`. Stub bodies are emitted inline right after the
guarded instruction, so the normal path always branches over them.

## Porting notes (rv64 follow-up)

Everything arch-independent (walk, cache policy, labels/fixups, trap
placement, call protocol) lives in `wasm/jit.c`; a new backend
implements `wasm/jit.h`'s `wja_*`, keeps the same abstract-register
semantics above, and maps them onto its own physical registers (the
`wj_map`/`phys()` indirection already isolates that choice). The
`wj_run` entry contract (`fb` in the first arg, `t` in the second,
plain C return) is backend-independent and must not change.
