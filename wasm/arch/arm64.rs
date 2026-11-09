//! arm64 JIT backend: encodes one machine-code block per bytecode
//! instruction. Encodings are named-enum helpers, never raw hex literals
//! (same rule as the decoder; the C engine's arm64 pitfall list applies:
//! STP/LDP imm7 scaling, ADD imm12 unscaled vs LDR/STR imm12 scaled, the
//! cond field at bits 3:0 of b.cond, trap stubs branch over the normal path).
//!
//! Block ABI: `extern "C" fn(vm: *mut Vm)`; x19 holds `vm` (callee-saved),
//! x16 is the helper-call target. Simple ops (control, locals, globals,
//! consts, non-trapping int ALU) are inlined; everything else calls
//! `jh_exec_slow(vm, pc)`, which runs the interpreter's match for that one
//! instruction — the JIT architecture is proven first, then more ops go
//! native incrementally.

use alloc::boxed::Box;
use alloc::vec::Vec;

use crate::binary::Module;
use crate::bytecode::{Func, Instr, NumOp};
use crate::jit::{self, CompiledFunc, JITBackend};
use crate::Error;

// ============================================================================
// Registers + condition codes (named, no raw numbers)
// ============================================================================

#[derive(Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum Reg {
    X0, X1, X2, X3, X4, X5, X9, X10, X16, X19, X20, X21, X30, SP, ZR,
}

impl Reg {
    fn x(self) -> u32 {
        match self {
            Reg::X0 => 0, Reg::X1 => 1, Reg::X2 => 2, Reg::X3 => 3, Reg::X4 => 4,
            Reg::X5 => 5, Reg::X9 => 9, Reg::X10 => 10, Reg::X16 => 16, Reg::X19 => 19,
            Reg::X20 => 20, Reg::X21 => 21, Reg::X30 => 30, Reg::SP => 31, Reg::ZR => 31,
        }
    }
    fn w(self) -> u32 {
        self.x()
    }
}

/// Condition codes (the cond field lives at bits 3:0 of b.cond).
#[derive(Clone, Copy)]
#[allow(dead_code)]
pub enum Cond {
    Eq, Ne, Hs, Lo, Mi, Pl, Vs, Vc, Hi, Ls, Ge, Lt, Gt, Le,
}

impl Cond {
    fn bits(self) -> u32 {
        match self {
            Cond::Eq => 0, Cond::Ne => 1, Cond::Hs => 2, Cond::Lo => 3,
            Cond::Mi => 4, Cond::Pl => 5, Cond::Vs => 6, Cond::Vc => 7,
            Cond::Hi => 8, Cond::Ls => 9, Cond::Ge => 0xA, Cond::Lt => 0xB,
            Cond::Gt => 0xC, Cond::Le => 0xD,
        }
    }
    fn inv(self) -> Cond {
        match self {
            Cond::Eq => Cond::Ne, Cond::Ne => Cond::Eq, Cond::Hs => Cond::Lo,
            Cond::Lo => Cond::Hs, Cond::Mi => Cond::Pl, Cond::Pl => Cond::Mi,
            Cond::Vs => Cond::Vc, Cond::Vc => Cond::Vs, Cond::Hi => Cond::Ls,
            Cond::Ls => Cond::Hi, Cond::Ge => Cond::Lt, Cond::Lt => Cond::Ge,
            Cond::Gt => Cond::Le, Cond::Le => Cond::Gt,
        }
    }
}

// ============================================================================
// Encoder
// ============================================================================

pub struct Enc {
    pub buf: Vec<u8>,
    /// set by trap_check: the block ends with its own epilogue+trap path
    pub trapped: bool,
}

impl Enc {
    fn word(&mut self, w: u32) {
        self.buf.extend_from_slice(&w.to_le_bytes());
    }

    /// words emitted so far (for branch offsets)
    fn pc(&self) -> usize {
        self.buf.len() / 4
    }

    // --- moves ---------------------------------------------------------------
    fn movz(&mut self, rd: Reg, imm: u64, shift: u32) {
        let hw = shift / 16;
        self.word(0xD280_0000 | (hw << 21) | (((imm >> shift) & 0xFFFF) as u32) << 5 | rd.x());
    }

    fn movk(&mut self, rd: Reg, imm: u64, shift: u32) {
        let hw = shift / 16;
        self.word(0xF280_0000 | (hw << 21) | (((imm >> shift) & 0xFFFF) as u32) << 5 | rd.x());
    }

    fn movz_w(&mut self, rd: Reg, imm: u32) {
        self.word(0x5280_0000 | ((imm & 0xFFFF) << 5) | rd.w());
    }

    fn movk_w(&mut self, rd: Reg, imm: u32, shift: u32) {
        let hw = shift / 16;
        self.word(0x7280_0000 | (hw << 21) | (((imm >> shift) & 0xFFFF) << 5) | rd.w());
    }

    /// mov xd, xm (orr xd, xzr, xm)
    fn mov(&mut self, rd: Reg, rm: Reg) {
        self.word(0xAA00_03E0 | (rm.x() << 16) | rd.x());
    }

    /// mov w?, w? (32-bit mov)
    fn mov_w(&mut self, rd: Reg, rm: Reg) {
        self.word(0x2A00_03E0 | (rm.w() << 16) | rd.w());
    }

    /// load a full 64-bit immediate into rd
    fn mov_imm(&mut self, rd: Reg, v: u64) {
        self.movz(rd, v, 0);
        self.movk(rd, v, 16);
        self.movk(rd, v, 32);
        self.movk(rd, v, 48);
    }

    /// load a 32-bit immediate into wd
    fn mov_imm_w(&mut self, rd: Reg, v: u32) {
        self.movz_w(rd, v);
        self.movk_w(rd, v, 16);
    }

    // --- ALU (register) --------------------------------------------------------
    fn alu3(&mut self, base64: u32, base32: u32, rd: Reg, rn: Reg, rm: Reg, w: bool) {
        let base = if w { base32 } else { base64 };
        self.word(base | (rm.x() << 16) | (rn.x() << 5) | rd.x());
    }

    fn add(&mut self, rd: Reg, rn: Reg, rm: Reg, w: bool) {
        self.alu3(0x8B00_0000, 0x0B00_0000, rd, rn, rm, w);
    }

    fn sub(&mut self, rd: Reg, rn: Reg, rm: Reg, w: bool) {
        self.alu3(0xCB00_0000, 0x4B00_0000, rd, rn, rm, w);
    }

    fn and(&mut self, rd: Reg, rn: Reg, rm: Reg, w: bool) {
        self.alu3(0x8A00_0000, 0x0A00_0000, rd, rn, rm, w);
    }

    fn orr(&mut self, rd: Reg, rn: Reg, rm: Reg, w: bool) {
        self.alu3(0xAA00_0000, 0x2A00_0000, rd, rn, rm, w);
    }

    fn eor(&mut self, rd: Reg, rn: Reg, rm: Reg, w: bool) {
        self.alu3(0xCA00_0000, 0x4A00_0000, rd, rn, rm, w);
    }

    fn mul(&mut self, rd: Reg, rn: Reg, rm: Reg, w: bool) {
        // MUL = MADD rd, rn, rm, xzr
        let base = if w { 0x1B00_0000 } else { 0x9B00_0000 };
        self.word(base | (rm.x() << 16) | (31 << 10) | (rn.x() << 5) | rd.x());
    }

    /// variable shifts: LSLV/ASRV/LSRV/RORV
    fn shift_var(&mut self, kind: ShiftKind, rd: Reg, rn: Reg, rm: Reg, w: bool) {
        let base = match (kind, w) {
            (ShiftKind::Lsl, false) => 0x9AC0_2000,
            (ShiftKind::Lsl, true) => 0x1AC0_2000,
            (ShiftKind::Asr, false) => 0x9AC0_2800,
            (ShiftKind::Asr, true) => 0x1AC0_2800,
            (ShiftKind::Lsr, false) => 0x9AC0_2400,
            (ShiftKind::Lsr, true) => 0x1AC0_2400,
            (ShiftKind::Ror, false) => 0x9AC0_2C00,
            (ShiftKind::Ror, true) => 0x1AC0_2C00,
        };
        self.word(base | (rm.x() << 16) | (rn.x() << 5) | rd.x());
    }

    fn clz(&mut self, rd: Reg, rn: Reg, w: bool) {
        let base = if w { 0x5AC0_1000 } else { 0xDAC0_1000 };
        self.word(base | (rn.x() << 5) | rd.x());
    }

    /// cmp xn, xm (subs zr, xn, xm)
    fn cmp(&mut self, rn: Reg, rm: Reg, w: bool) {
        let base = if w { 0x6B00_001F } else { 0xEB00_001F };
        self.word(base | (rm.x() << 16) | (rn.x() << 5));
    }

    /// cset xd, cc  (csinc xd, xzr, xzr, cc^1)
    fn cset(&mut self, rd: Reg, cc: Cond, w: bool) {
        let base = if w { 0x1A9F_07E0 } else { 0x9A9F_07E0 };
        self.word(base | ((cc.inv().bits()) << 12) | rd.x());
    }

    // --- branches / calls ------------------------------------------------------
    /// b.cond with a word offset from THIS instruction (negative = backward)
    fn b_cond(&mut self, cc: Cond, off_words: i32) {
        let imm19 = (off_words as u32) & 0x7FFFF;
        self.word(0x5400_0000 | (imm19 << 5) | cc.bits());
    }

    fn b(&mut self, off_words: i32) {
        let imm26 = (off_words as u32) & 0x3FFFFFF;
        self.word(0x1400_0000 | imm26);
    }

    fn cbz(&mut self, rt: Reg, off_words: i32, w: bool) {
        let base = if w { 0x3400_0000 } else { 0xB400_0000 };
        let imm19 = (off_words as u32) & 0x7FFFF;
        self.word(base | (imm19 << 5) | rt.x());
    }

    fn cbnz(&mut self, rt: Reg, off_words: i32, w: bool) {
        let base = if w { 0x3500_0000 } else { 0xB500_0000 };
        let imm19 = (off_words as u32) & 0x7FFFF;
        self.word(base | (imm19 << 5) | rt.x());
    }

    fn blr(&mut self, rn: Reg) {
        self.word(0xD63F_0000 | (rn.x() << 5));
    }

    fn ret(&mut self) {
        self.word(0xD65F_03C0);
    }

    /// call a helper by absolute address (address loaded into x16)
    fn call_helper(&mut self, addr: usize) {
        self.mov_imm(Reg::X16, addr as u64);
        self.blr(Reg::X16);
    }

    // --- prologue / epilogue ---------------------------------------------------
    /// stp x29, x30, [sp, #-16]! ; mov x29, sp ; mov x19, x0
    /// (x30/lr MUST be saved: helper calls via blr clobber it)
    fn prologue(&mut self) {
        self.word(0xA9BF_7BFD); // stp x29, x30, [sp, #-16]!
        self.word(0x9100_03FD); // mov x29, sp
        self.mov(Reg::X19, Reg::X0);
    }

    /// ldp x29, x30, [sp], #16 ; ret
    fn epilogue(&mut self) {
        self.word(0xA8C1_7BFD); // ldp x29, x30, [sp], #16
        self.ret();
    }
}

#[derive(Clone, Copy)]
enum ShiftKind {
    Lsl,
    Asr,
    Lsr,
    Ror,
}

// ============================================================================
// Backend
// ============================================================================

pub struct Arm64JIT;

impl Arm64JIT {
    pub fn new() -> Result<Arm64JIT, Error> {
        Ok(Arm64JIT)
    }
}

/// helper fn pointer -> absolute address (loaded into x16 by call_helper)
macro_rules! haddr {
    ($f:expr) => {
        $f as usize
    };
}

/// One compiled function: code buffer + per-pc entry table + br_table side
/// data (kept alive for jh_br_table's depths pointer).
pub struct CompiledArm64 {
    base: *const u8,
    entries: Vec<*const u8>,
    side: Vec<u32>,
    _code: Vec<u8>, // keeps the allocation alive
}

impl CompiledFunc for CompiledArm64 {
    fn entry(&self, pc: usize) -> *const u8 {
        self.entries[pc]
    }

    fn len_pcs(&self) -> usize {
        self.entries.len()
    }
}

impl JITBackend for Arm64JIT {
    fn compile_func(&mut self, _m: &Module, f: &Func) -> Result<Box<dyn CompiledFunc>, Error> {
        let mut enc = Enc { buf: Vec::new(), trapped: false };
        let mut side: Vec<u32> = Vec::new();
        let mut offsets = Vec::with_capacity(f.code.len());
        for (pc, instr) in f.code.iter().enumerate() {
            offsets.push(enc.buf.len());
            compile_instr(&mut enc, instr, &mut side, pc);
        }
        let size = enc.buf.len().max(16);
        let base = jit::alloc_code(size)?;
        unsafe {
            core::ptr::copy_nonoverlapping(enc.buf.as_ptr(), base as *mut u8, enc.buf.len());
        }
        jit::seal_exec(base, size)?;
        let entries: Vec<*const u8> = offsets
            .iter()
            .map(|off| unsafe { base.add(*off) as *const u8 })
            .collect();
        Ok(Box::new(CompiledArm64 {
            base,
            entries,
            side,
            _code: enc.buf,
        }))
    }
}

/// Compile one instruction to a block. `side` accumulates br_table depth
/// tables (the block gets a pointer to them).
fn compile_instr(enc: &mut Enc, instr: &Instr, side: &mut Vec<u32>, pc: usize) {
    enc.prologue();
    enc.trapped = false;
    compile_instr_body(enc, instr, side, pc);
    if !enc.trapped {
        enc.epilogue();
    }
}

fn compile_instr_body(enc: &mut Enc, instr: &Instr, side: &mut Vec<u32>, pc: usize) {
    match instr {
        Instr::Unreachable => {
            enc.mov(Reg::X0, Reg::X19);
            enc.call_helper(haddr!(jit::jh_unreachable as extern "C" fn(*mut crate::interp::Vm)));
        }
        Instr::Br { depth } => {
            enc.mov(Reg::X0, Reg::X19);
            enc.mov_imm_w(Reg::X1, *depth);
            enc.call_helper(haddr!(jit::jh_branch as extern "C" fn(*mut crate::interp::Vm, u32)));
        }
        Instr::BrIf { depth } => {
            // w0 = cond; if zero skip the branch
            enc.mov(Reg::X0, Reg::X19);
            enc.call_helper(haddr!(jit::jh_pop_i32 as extern "C" fn(*mut crate::interp::Vm) -> i32));
            // offset from the cbz: itself (1) + mov x0 (1) + mov_imm_w (2) + call_helper (5) = 9
            enc.cbz(Reg::X0, 9, true);
            enc.mov(Reg::X0, Reg::X19);
            enc.mov_imm_w(Reg::X1, *depth);
            enc.call_helper(haddr!(jit::jh_branch as extern "C" fn(*mut crate::interp::Vm, u32)));
        }
        Instr::BrTable { targets, default } => {
            let base = side.len();
            side.extend_from_slice(targets);
            let side_ptr = side.as_ptr() as usize + base * 4;
            enc.mov(Reg::X0, Reg::X19);
            enc.mov_imm(Reg::X1, side_ptr as u64);
            enc.mov_imm_w(Reg::X2, targets.len() as u32);
            enc.mov_imm_w(Reg::X3, *default);
            enc.call_helper(haddr!(jit::jh_br_table as extern "C" fn(*mut crate::interp::Vm, *const u32, u32, u32)));
        }
        Instr::Return => {
            enc.mov(Reg::X0, Reg::X19);
            enc.call_helper(haddr!(jit::jh_ret as extern "C" fn(*mut crate::interp::Vm)));
        }
        Instr::Call { func } => {
            enc.mov(Reg::X0, Reg::X19);
            enc.mov_imm_w(Reg::X1, *func);
            enc.call_helper(haddr!(jit::jh_call as extern "C" fn(*mut crate::interp::Vm, u32) -> u64));
            trap_check(enc);
        }
        Instr::Drop => {
            enc.mov(Reg::X0, Reg::X19);
            enc.call_helper(haddr!(jit::jh_pop as extern "C" fn(*mut crate::interp::Vm) -> jit::RawVal));
        }
        Instr::Select | Instr::CallIndirect { .. } | Instr::TableInit { .. }
        | Instr::ElemDrop(_) | Instr::TableCopy { .. } | Instr::TableGrow(_)
        | Instr::TableSize(_) | Instr::TableFill(_) | Instr::TableGet(_)
        | Instr::TableSet(_) | Instr::Load { .. } | Instr::Store { .. }
        | Instr::MemorySize | Instr::MemoryGrow | Instr::MemoryInit { .. }
        | Instr::DataDrop(_) | Instr::MemoryCopy | Instr::MemoryFill
        | Instr::RefNull(_) | Instr::RefIsNull | Instr::RefFunc(_) => {
            exec_slow(enc, pc);
        }
        Instr::LocalGet(i) => {
            enc.mov(Reg::X0, Reg::X19);
            enc.mov_imm_w(Reg::X1, *i);
            enc.call_helper(haddr!(jit::jh_local_get as extern "C" fn(*mut crate::interp::Vm, u32) -> jit::RawVal));
            // result RawVal in x0(tag), x1(payload) -> jh_push(vm, RawVal)
            enc.mov(Reg::X2, Reg::X1);
            enc.mov(Reg::X1, Reg::X0);
            enc.mov(Reg::X0, Reg::X19);
            enc.call_helper(haddr!(jit::jh_push as extern "C" fn(*mut crate::interp::Vm, jit::RawVal)));
        }
        Instr::LocalSet(i) => {
            enc.mov(Reg::X0, Reg::X19);
            enc.call_helper(haddr!(jit::jh_pop as extern "C" fn(*mut crate::interp::Vm) -> jit::RawVal));
            // x0=tag, x1=payload -> args (vm, i, tag, payload) = x0..x3
            enc.mov(Reg::X3, Reg::X1);
            enc.mov(Reg::X2, Reg::X0);
            enc.mov_imm_w(Reg::X1, *i);
            enc.mov(Reg::X0, Reg::X19);
            enc.call_helper(haddr!(jit::jh_local_set as extern "C" fn(*mut crate::interp::Vm, u32, jit::RawVal)));
        }
        Instr::LocalTee(i) => {
            enc.mov(Reg::X0, Reg::X19);
            enc.call_helper(haddr!(jit::jh_pop as extern "C" fn(*mut crate::interp::Vm) -> jit::RawVal));
            // x0=tag, x1=payload -> args (vm, i, tag, payload) = x0..x3
            enc.mov(Reg::X3, Reg::X1);
            enc.mov(Reg::X2, Reg::X0);
            enc.mov_imm_w(Reg::X1, *i);
            enc.mov(Reg::X0, Reg::X19);
            enc.call_helper(haddr!(jit::jh_local_tee as extern "C" fn(*mut crate::interp::Vm, u32, jit::RawVal) -> jit::RawVal));
            // tee returns the value in (x0=tag, x1=payload): push it back
            enc.mov(Reg::X2, Reg::X1);
            enc.mov(Reg::X1, Reg::X0);
            enc.mov(Reg::X0, Reg::X19);
            enc.call_helper(haddr!(jit::jh_push as extern "C" fn(*mut crate::interp::Vm, jit::RawVal)));
        }
        Instr::GlobalGet(i) => {
            enc.mov(Reg::X0, Reg::X19);
            enc.mov_imm_w(Reg::X1, *i);
            enc.call_helper(haddr!(jit::jh_global_get as extern "C" fn(*mut crate::interp::Vm, u32) -> jit::RawVal));
            enc.mov(Reg::X2, Reg::X1);
            enc.mov(Reg::X1, Reg::X0);
            enc.mov(Reg::X0, Reg::X19);
            enc.call_helper(haddr!(jit::jh_push as extern "C" fn(*mut crate::interp::Vm, jit::RawVal)));
        }
        Instr::GlobalSet(i) => {
            enc.mov(Reg::X0, Reg::X19);
            enc.call_helper(haddr!(jit::jh_pop as extern "C" fn(*mut crate::interp::Vm) -> jit::RawVal));
            enc.mov(Reg::X3, Reg::X1);
            enc.mov(Reg::X2, Reg::X0);
            enc.mov_imm_w(Reg::X1, *i);
            enc.mov(Reg::X0, Reg::X19);
            enc.call_helper(haddr!(jit::jh_global_set as extern "C" fn(*mut crate::interp::Vm, u32, jit::RawVal)));
        }
        Instr::I32Const(v) => {
            enc.mov_imm_w(Reg::X1, *v as u32);
            enc.mov(Reg::X0, Reg::X19);
            enc.call_helper(haddr!(jit::jh_push_i32 as extern "C" fn(*mut crate::interp::Vm, i32)));
        }
        Instr::I64Const(v) => {
            enc.mov_imm(Reg::X1, *v as u64);
            enc.mov(Reg::X0, Reg::X19);
            enc.call_helper(haddr!(jit::jh_push_i64 as extern "C" fn(*mut crate::interp::Vm, i64)));
        }
        Instr::F32Const(b) => {
            enc.mov_imm_w(Reg::X1, *b);
            enc.mov(Reg::X0, Reg::X19);
            enc.call_helper(haddr!(jit::jh_push_f32 as extern "C" fn(*mut crate::interp::Vm, u32)));
        }
        Instr::F64Const(b) => {
            enc.mov_imm(Reg::X1, *b);
            enc.mov(Reg::X0, Reg::X19);
            enc.call_helper(haddr!(jit::jh_push_f64 as extern "C" fn(*mut crate::interp::Vm, u64)));
        }
        Instr::Num(op) => compile_num(enc, *op, pc),
        // Block/Loop/If/Jmp/End: runtime control-stack ops via exec_slow
        Instr::Block { .. } | Instr::Loop { .. } | Instr::If { .. } | Instr::Jmp { .. } | Instr::End => {
            exec_slow(enc, pc);
        }
    }
}

/// Emit `jh_exec_slow(vm, pc)` — run the interpreter's match for this instr.
fn exec_slow(enc: &mut Enc, pc: usize) {
    enc.mov(Reg::X0, Reg::X19);
    enc.mov_imm_w(Reg::X1, pc as u32);
    enc.call_helper(haddr!(jit::jh_exec_slow as extern "C" fn(*mut crate::interp::Vm, u32) -> u64));
    trap_check(enc);
}

/// End a block whose last helper call returned a trap code in x0: on trap,
/// call jh_trap(vm, code) and return; else just return. Replaces the epilogue.
fn trap_check(enc: &mut Enc) {
    enc.trapped = true;
    enc.cbnz(Reg::X0, 3, false); // skip epilogue (ldp+ret) to the trap path
    enc.epilogue();
    // trap path: jh_trap(vm, code)
    enc.mov(Reg::X1, Reg::X0);
    enc.mov(Reg::X0, Reg::X19);
    enc.call_helper(haddr!(jit::jh_trap as extern "C" fn(*mut crate::interp::Vm, u64)));
    enc.epilogue();
}

/// Numeric ops: inline the non-trapping int ops, exec_slow the rest.
fn compile_num(enc: &mut Enc, op: NumOp, pc: usize) {
    use NumOp::*;
    match op {
        // ---- inline i32 ----
        I32Add | I32Sub | I32Mul | I32And | I32Or | I32Xor | I32Shl | I32ShrS
        | I32ShrU | I32Eq | I32Ne | I32LtS | I32LtU
        | I32GtS | I32GtU | I32LeS | I32LeU | I32GeS | I32GeU => {
            enc.mov(Reg::X0, Reg::X19);
            enc.call_helper(haddr!(jit::jh_pop_i32 as extern "C" fn(*mut crate::interp::Vm) -> i32));
            enc.mov(Reg::X20, Reg::X0);
            enc.mov(Reg::X0, Reg::X19);
            enc.call_helper(haddr!(jit::jh_pop_i32 as extern "C" fn(*mut crate::interp::Vm) -> i32));
            // w0 = a, w20 = b
            match op {
                I32Add => enc.add(Reg::X0, Reg::X0, Reg::X20, true),
                I32Sub => enc.sub(Reg::X0, Reg::X0, Reg::X20, true),
                I32Mul => enc.mul(Reg::X0, Reg::X0, Reg::X20, true),
                I32And => enc.and(Reg::X0, Reg::X0, Reg::X20, true),
                I32Or => enc.orr(Reg::X0, Reg::X0, Reg::X20, true),
                I32Xor => enc.eor(Reg::X0, Reg::X0, Reg::X20, true),
                I32Shl => enc.shift_var(ShiftKind::Lsl, Reg::X0, Reg::X0, Reg::X20, true),
                I32ShrS => enc.shift_var(ShiftKind::Asr, Reg::X0, Reg::X0, Reg::X20, true),
                I32ShrU => enc.shift_var(ShiftKind::Lsr, Reg::X0, Reg::X0, Reg::X20, true),
                _ => {
                    // relations: cmp a, b; cset
                    enc.cmp(Reg::X0, Reg::X20, true);
                    let cc = match op {
                        I32Eq => Cond::Eq, I32Ne => Cond::Ne,
                        I32LtS => Cond::Lt, I32LtU => Cond::Lo,
                        I32GtS => Cond::Gt, I32GtU => Cond::Hi,
                        I32LeS => Cond::Le, I32LeU => Cond::Ls,
                        I32GeS => Cond::Ge, I32GeU => Cond::Hs,
                        _ => unreachable!(),
                    };
                    enc.cset(Reg::X0, cc, true);
                }
            }
            enc.mov(Reg::X1, Reg::X0);
            enc.mov(Reg::X0, Reg::X19);
            enc.call_helper(haddr!(jit::jh_push_i32 as extern "C" fn(*mut crate::interp::Vm, i32)));
        }
        // ---- inline i64 ----
        I64Add | I64Sub | I64Mul | I64And | I64Or | I64Xor | I64Shl | I64ShrS
        | I64ShrU | I64Eq | I64Ne | I64LtS | I64LtU
        | I64GtS | I64GtU | I64LeS | I64LeU | I64GeS | I64GeU => {
            enc.mov(Reg::X0, Reg::X19);
            enc.call_helper(haddr!(jit::jh_pop_i64 as extern "C" fn(*mut crate::interp::Vm) -> i64));
            enc.mov(Reg::X20, Reg::X0);
            enc.mov(Reg::X0, Reg::X19);
            enc.call_helper(haddr!(jit::jh_pop_i64 as extern "C" fn(*mut crate::interp::Vm) -> i64));
            match op {
                I64Add => enc.add(Reg::X0, Reg::X0, Reg::X20, false),
                I64Sub => enc.sub(Reg::X0, Reg::X0, Reg::X20, false),
                I64Mul => enc.mul(Reg::X0, Reg::X0, Reg::X20, false),
                I64And => enc.and(Reg::X0, Reg::X0, Reg::X20, false),
                I64Or => enc.orr(Reg::X0, Reg::X0, Reg::X20, false),
                I64Xor => enc.eor(Reg::X0, Reg::X0, Reg::X20, false),
                I64Shl => enc.shift_var(ShiftKind::Lsl, Reg::X0, Reg::X0, Reg::X20, false),
                I64ShrS => enc.shift_var(ShiftKind::Asr, Reg::X0, Reg::X0, Reg::X20, false),
                I64ShrU => enc.shift_var(ShiftKind::Lsr, Reg::X0, Reg::X0, Reg::X20, false),
                _ => {
                    enc.cmp(Reg::X0, Reg::X20, false);
                    let cc = match op {
                        I64Eq => Cond::Eq, I64Ne => Cond::Ne,
                        I64LtS => Cond::Lt, I64LtU => Cond::Lo,
                        I64GtS => Cond::Gt, I64GtU => Cond::Hi,
                        I64LeS => Cond::Le, I64LeU => Cond::Ls,
                        I64GeS => Cond::Ge, I64GeU => Cond::Hs,
                        _ => unreachable!(),
                    };
                    enc.cset(Reg::X0, cc, false);
                }
            }
            // result is i32 (relations) or i64 — cset produces 0/1 (fits i32
            // push); arithmetic results push as i64. Distinguish:
            match op {
                I64Eq | I64Ne | I64LtS | I64LtU | I64GtS | I64GtU | I64LeS | I64LeU
                | I64GeS | I64GeU => {
                    enc.mov_w(Reg::X1, Reg::X0);
                    enc.mov(Reg::X0, Reg::X19);
                    enc.call_helper(haddr!(jit::jh_push_i32 as extern "C" fn(*mut crate::interp::Vm, i32)));
                }
                _ => {
                    enc.mov(Reg::X1, Reg::X0);
                    enc.mov(Reg::X0, Reg::X19);
                    enc.call_helper(haddr!(jit::jh_push_i64 as extern "C" fn(*mut crate::interp::Vm, i64)));
                }
            }
        }
        I32Eqz | I64Eqz => {
            let w = matches!(op, I32Eqz);
            enc.mov(Reg::X0, Reg::X19);
            if w {
                enc.call_helper(haddr!(jit::jh_pop_i32 as extern "C" fn(*mut crate::interp::Vm) -> i32));
                enc.cmp(Reg::X0, Reg::ZR, true);
            } else {
                enc.call_helper(haddr!(jit::jh_pop_i64 as extern "C" fn(*mut crate::interp::Vm) -> i64));
                enc.cmp(Reg::X0, Reg::ZR, false);
            }
            enc.cset(Reg::X0, Cond::Eq, false);
            enc.mov_w(Reg::X1, Reg::X0);
            enc.mov(Reg::X0, Reg::X19);
            enc.call_helper(haddr!(jit::jh_push_i32 as extern "C" fn(*mut crate::interp::Vm, i32)));
        }
        I32Clz => {
            enc.mov(Reg::X0, Reg::X19);
            enc.call_helper(haddr!(jit::jh_pop_i32 as extern "C" fn(*mut crate::interp::Vm) -> i32));
            enc.clz(Reg::X0, Reg::X0, true);
            enc.mov_w(Reg::X1, Reg::X0);
            enc.mov(Reg::X0, Reg::X19);
            enc.call_helper(haddr!(jit::jh_push_i32 as extern "C" fn(*mut crate::interp::Vm, i32)));
        }
        I64Clz => {
            enc.mov(Reg::X0, Reg::X19);
            enc.call_helper(haddr!(jit::jh_pop_i64 as extern "C" fn(*mut crate::interp::Vm) -> i64));
            enc.clz(Reg::X0, Reg::X0, false);
            enc.mov(Reg::X1, Reg::X0);
            enc.mov(Reg::X0, Reg::X19);
            enc.call_helper(haddr!(jit::jh_push_i64 as extern "C" fn(*mut crate::interp::Vm, i64)));
        }
        // everything else (trapping int ops, FP, conversions) via the interp
        _ => exec_slow(enc, pc),
    }
}


