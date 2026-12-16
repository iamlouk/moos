//! Fused-basic-block JIT: each block is `extern "C" fn(vm)` and leaves the
//! next pc in `frame.pc`. The arch-neutral driver below is generic over
//! [`JITBackend`], the per-arch emitter (register file + encodings); wasm
//! calls and cold paths go through the jh_* helpers.

use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::vec::Vec;

use crate::binary::{Module, ValType};
use crate::bytecode::{analyze, Func, FuncLayout, Instr, Kind, NumOp};
use crate::interp::layout as L;
use crate::interp::{Instance, Store, Trap, Val, Vm};
use crate::Error;

/// One compiled function: machine code with one entry block per pc.
pub trait CompiledFunc {
    /// Entry block for the instruction at `pc` (C ABI `fn(*mut Vm)`).
    fn entry(&self, pc: usize) -> *const u8;
    fn len_pcs(&self) -> usize;
}

/// Arch-neutral condition (semantic; each backend maps it to its flags).
#[derive(Clone, Copy)]
pub enum Cond {
    Eq,
    Ne,
    Hs,
    Lo,
    Mi,
    Pl,
    Vs,
    Vc,
    Hi,
    Ls,
    Ge,
    Lt,
    Gt,
    Le,
}

impl Cond {
    pub(crate) fn inv(self) -> Cond {
        match self {
            Cond::Eq => Cond::Ne,
            Cond::Ne => Cond::Eq,
            Cond::Hs => Cond::Lo,
            Cond::Lo => Cond::Hs,
            Cond::Mi => Cond::Pl,
            Cond::Pl => Cond::Mi,
            Cond::Vs => Cond::Vc,
            Cond::Vc => Cond::Vs,
            Cond::Hi => Cond::Ls,
            Cond::Ls => Cond::Hi,
            Cond::Ge => Cond::Lt,
            Cond::Lt => Cond::Ge,
            Cond::Gt => Cond::Le,
            Cond::Le => Cond::Gt,
        }
    }
}

/// Float relation with wasm semantics (NaN handled per op).
#[derive(Clone, Copy)]
pub enum FRel {
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
    Nan,
}

#[derive(Clone, Copy)]
pub enum ShiftKind {
    Lsl,
    Asr,
    Lsr,
    Ror,
}

/// Integer ALU op for the fused const-immediate variants.
#[derive(Clone, Copy)]
pub enum AluOp {
    Add,
    Sub,
    And,
    Or,
    Xor,
}

/// Per-arch emitter: register file + instruction encodings. The shared driver
/// only ever touches machine code through these methods.
pub trait JITBackend {
    type Reg: Copy + Eq;

    const VM: Self::Reg; // pinned Vm pointer for the whole block
    const FRAME_BASE: Self::Reg; // current frame's base slot index
    /// stack.ptr + frame_base * VAL_SIZE: cached address of local slot 0;
    /// refreshed after the prologue, the block-grow loop and any helper
    /// that may reallocate the stack
    const FRAME_PTR: Self::Reg;
    const ZR: Self::Reg;
    const RET0: Self::Reg;
    const SCRATCH_A: Self::Reg;
    const SCRATCH_B: Self::Reg;
    const SCRATCH_C: Self::Reg;
    const SCRATCH_D: Self::Reg;
    const INT_STAGE: Self::Reg; // int result staging
    const MEM_ADDR: Self::Reg; // memory base operand
    const EA: Self::Reg; // effective address
    const HELPER: Self::Reg; // helper call target
    const FP_STAGE: Self::Reg; // FP result staging
    const FP_SCRATCH_A: Self::Reg;
    const FP_SCRATCH_B: Self::Reg;

    /// fresh emitter (one code buffer per function)
    fn fresh(&self) -> Self;
    /// argument register i (C ABI), i in 0..6; RET0 is the return value
    fn arg(i: usize) -> Self::Reg;
    /// int-window register for window slot i (callee-saved)
    fn win_x(i: usize) -> Self::Reg;
    /// fp-window register for window slot i (callee-saved)
    fn win_d(i: usize) -> Self::Reg;
    fn int_win_idx(r: Self::Reg) -> usize;
    fn fp_win_idx(r: Self::Reg) -> usize;

    fn pc(&self) -> usize; // word index of the next instruction
    fn take_code(&mut self) -> Vec<u8>;

    fn mov(&mut self, rd: Self::Reg, rm: Self::Reg);
    fn mov_w(&mut self, rd: Self::Reg, rm: Self::Reg); // 32-bit, zero-extends
    fn mov_imm(&mut self, rd: Self::Reg, v: u64);
    fn mov_imm_w(&mut self, rd: Self::Reg, v: u32);
    fn add(&mut self, rd: Self::Reg, rn: Self::Reg, rm: Self::Reg, w: bool);
    fn sub(&mut self, rd: Self::Reg, rn: Self::Reg, rm: Self::Reg, w: bool);
    fn and(&mut self, rd: Self::Reg, rn: Self::Reg, rm: Self::Reg, w: bool);
    fn orr(&mut self, rd: Self::Reg, rn: Self::Reg, rm: Self::Reg, w: bool);
    fn eor(&mut self, rd: Self::Reg, rn: Self::Reg, rm: Self::Reg, w: bool);
    fn mul(&mut self, rd: Self::Reg, rn: Self::Reg, rm: Self::Reg, w: bool);
    fn add_shifted(&mut self, rd: Self::Reg, rn: Self::Reg, rm: Self::Reg, amount: u32, w: bool);
    fn add_imm(&mut self, rd: Self::Reg, rn: Self::Reg, imm: u32, w: bool);
    /// ALU op with an immediate operand (imm = full-width value; for w the
    /// low 32 bits are the i32 operand)
    fn alu_imm(&mut self, op: AluOp, rd: Self::Reg, rn: Self::Reg, imm: u64, w: bool);
    /// record a compare of rn against an immediate (consumed like `cmp`)
    fn cmp_imm(&mut self, rn: Self::Reg, imm: u64, w: bool);
    /// shift by an immediate amount (amount pre-masked to the width)
    fn shift_imm(&mut self, kind: ShiftKind, rd: Self::Reg, rn: Self::Reg, amount: u32, w: bool);
    fn neg(&mut self, rd: Self::Reg, rm: Self::Reg, w: bool);
    fn shift_var(&mut self, kind: ShiftKind, rd: Self::Reg, rn: Self::Reg, rm: Self::Reg, w: bool);
    fn lsr_imm(&mut self, rd: Self::Reg, rn: Self::Reg, imm: u32, w: bool);
    fn sxtb(&mut self, rd: Self::Reg, rn: Self::Reg, w: bool);
    fn sxth(&mut self, rd: Self::Reg, rn: Self::Reg, w: bool);
    fn sxtw(&mut self, rd: Self::Reg, rn: Self::Reg);
    fn clz(&mut self, rd: Self::Reg, rn: Self::Reg, w: bool);
    fn ctz(&mut self, rd: Self::Reg, rn: Self::Reg, w: bool);
    fn popcnt(&mut self, rd: Self::Reg, rn: Self::Reg, w: bool);
    fn sdiv(&mut self, rd: Self::Reg, rn: Self::Reg, rm: Self::Reg, w: bool);
    fn udiv(&mut self, rd: Self::Reg, rn: Self::Reg, rm: Self::Reg, w: bool);
    fn msub(&mut self, rd: Self::Reg, rn: Self::Reg, rm: Self::Reg, ra: Self::Reg, w: bool); // rd = ra - rn*rm
    fn cmp(&mut self, rn: Self::Reg, rm: Self::Reg, w: bool);
    fn cset(&mut self, rd: Self::Reg, cc: Cond, w: bool);
    fn csel(&mut self, rd: Self::Reg, rn: Self::Reg, rm: Self::Reg, cc: Cond, w: bool);

    fn fadd(&mut self, rd: Self::Reg, rn: Self::Reg, rm: Self::Reg, d: bool);
    fn fsub(&mut self, rd: Self::Reg, rn: Self::Reg, rm: Self::Reg, d: bool);
    fn fmul(&mut self, rd: Self::Reg, rn: Self::Reg, rm: Self::Reg, d: bool);
    fn fdiv(&mut self, rd: Self::Reg, rn: Self::Reg, rm: Self::Reg, d: bool);
    /// wasm min/max semantics: a NaN operand yields a canonical NaN
    fn fmin(&mut self, rd: Self::Reg, rn: Self::Reg, rm: Self::Reg, d: bool);
    fn fmax(&mut self, rd: Self::Reg, rn: Self::Reg, rm: Self::Reg, d: bool);
    fn fsqrt(&mut self, rd: Self::Reg, rn: Self::Reg, d: bool);
    fn fabs(&mut self, rd: Self::Reg, rn: Self::Reg, d: bool);
    fn fneg(&mut self, rd: Self::Reg, rn: Self::Reg, d: bool);
    fn frintn(&mut self, rd: Self::Reg, rn: Self::Reg, d: bool);
    fn frintp(&mut self, rd: Self::Reg, rn: Self::Reg, d: bool);
    fn frintm(&mut self, rd: Self::Reg, rn: Self::Reg, d: bool);
    fn frintz(&mut self, rd: Self::Reg, rn: Self::Reg, d: bool);
    fn fcsel(&mut self, rd: Self::Reg, rn: Self::Reg, rm: Self::Reg, cc: Cond, d: bool);
    /// float->int convert (caller range/NaN-checks first when sat=false)
    fn fcvtfi(
        &mut self,
        rd: Self::Reg,
        rn: Self::Reg,
        src_d: bool,
        dst_x: bool,
        unsigned: bool,
        sat: bool,
    );
    /// int->float convert
    fn scvtf(&mut self, rd: Self::Reg, rn: Self::Reg, src_x: bool, dst_d: bool, unsigned: bool);
    /// f32<->f64 width convert
    fn fcvt_pd(&mut self, rd: Self::Reg, rn: Self::Reg, promote: bool);
    fn fmov_dd(&mut self, rd: Self::Reg, rn: Self::Reg);
    /// bit move between int and FP register; d = 64-bit
    fn fmov_xf(&mut self, rd: Self::Reg, rn: Self::Reg, to_fp: bool, d: bool);
    /// float relation -> 0/1 in rd (wasm NaN semantics)
    fn fcmp_rel(&mut self, rd: Self::Reg, ra: Self::Reg, rb: Self::Reg, rel: FRel, d: bool);
    /// emit a conditional branch (fixup) taken when `ra rel rb` holds
    fn b_fcmp_fix(&mut self, ra: Self::Reg, rb: Self::Reg, rel: FRel, d: bool) -> usize;

    fn ldr_x(&mut self, rt: Self::Reg, rn: Self::Reg, off: u32);
    fn str_x(&mut self, rt: Self::Reg, rn: Self::Reg, off: u32);
    fn ldr_w(&mut self, rt: Self::Reg, rn: Self::Reg, off: u32);
    fn str_w(&mut self, rt: Self::Reg, rn: Self::Reg, off: u32);
    fn ldrb(&mut self, rt: Self::Reg, rn: Self::Reg, off: u32);
    fn strb(&mut self, rt: Self::Reg, rn: Self::Reg, off: u32);
    fn ldrh(&mut self, rt: Self::Reg, rn: Self::Reg, off: u32);
    fn strh(&mut self, rt: Self::Reg, rn: Self::Reg, off: u32);
    fn ldrsb_w(&mut self, rt: Self::Reg, rn: Self::Reg, off: u32);
    fn ldrsb_x(&mut self, rt: Self::Reg, rn: Self::Reg, off: u32);
    fn ldrsh_w(&mut self, rt: Self::Reg, rn: Self::Reg, off: u32);
    fn ldrsh_x(&mut self, rt: Self::Reg, rn: Self::Reg, off: u32);
    fn ldrsw(&mut self, rt: Self::Reg, rn: Self::Reg, off: u32);
    fn ldr_d(&mut self, rt: Self::Reg, rn: Self::Reg, off: u32);
    fn str_d(&mut self, rt: Self::Reg, rn: Self::Reg, off: u32);
    fn str_s(&mut self, rt: Self::Reg, rn: Self::Reg, off: u32);

    /// unconditional branch with fixup; returns the fixup id
    fn b_fix(&mut self) -> usize;
    /// conditional branch with fixup
    fn b_cond_fix(&mut self, cc: Cond) -> usize;
    /// branch if reg is (non)zero with fixup
    fn cb_fix(&mut self, rt: Self::Reg, nz: bool, w: bool) -> usize;
    /// patch a fixup to branch to word index `target`
    fn patch_fix(&mut self, at: usize, target: usize);
    /// call a helper by absolute address (C ABI)
    fn call_helper(&mut self, addr: usize);
    fn prologue(&mut self, save_fp: bool);
    fn epilogue(&mut self, save_fp: bool);
}

/// helper fn pointer -> absolute address
macro_rules! haddr {
    ($f:expr) => {
        $f as usize
    };
}

/// log2 of the 16-byte stack slot (Val) size: slot index -> byte offset.
const VAL_SIZE_SHIFT: u32 = 4;
/// wasm memory page is 64 KiB: memory.size = mem_len >> WASM_PAGE_SHIFT.
const WASM_PAGE_SHIFT: u32 = 16;
/// number of int / FP registers in the operand window. 7 (not 8) leaves one
/// callee-saved reg for FRAME_PTR.
const WINDOW: usize = 7;
/// largest load/store offset encodable on both backends (rv64 imm12).
const LDST_IMM_MAX: u32 = 2040;

/// Trapping float->int trunc bounds (hi, lo, lo_rel) as source-width bit
/// patterns; the caller range-checks with fcmp before converting.
fn trunc_bounds(src_d: bool, dst_x: bool, unsigned: bool) -> (u64, u64, FRel) {
    let (hi_f, lo_f, lo_le): (f64, f64, bool) = match (dst_x, unsigned) {
        (false, false) => (
            (1u32 << 31) as f64,
            if src_d {
                -((1u32 << 31) as f64) - 1.0
            } else {
                -((1u32 << 31) as f64)
            },
            src_d,
        ),
        (false, true) => ((1u64 << 32) as f64, -1.0, true),
        (true, false) => ((1u64 << 63) as f64, -((1u64 << 63) as f64), false),
        (true, true) => ((1u64 << 63) as f64 * 2.0, -1.0, true),
    };
    let lo_rel = if lo_le { FRel::Le } else { FRel::Lt };
    if src_d {
        (hi_f.to_bits(), lo_f.to_bits(), lo_rel)
    } else {
        (
            (hi_f as f32).to_bits() as u64,
            (lo_f as f32).to_bits() as u64,
            lo_rel,
        )
    }
}

/// const instr -> (value, is_i32_width)
fn const_val(i: &Instr) -> Option<(u64, bool)> {
    match i {
        Instr::I32Const(v) => Some((*v as u32 as u64, true)),
        Instr::I64Const(v) => Some((*v as u64, false)),
        _ => None,
    }
}

/// Is this numeric op i32-width?
fn num_op_is_w(op: NumOp) -> bool {
    use NumOp::*;
    matches!(
        op,
        I32Eqz
            | I32Eq
            | I32Ne
            | I32LtS
            | I32LtU
            | I32GtS
            | I32GtU
            | I32LeS
            | I32LeU
            | I32GeS
            | I32GeU
            | I32Add
            | I32Sub
            | I32Mul
            | I32And
            | I32Or
            | I32Xor
            | I32Shl
            | I32ShrS
            | I32ShrU
            | I32Rotl
            | I32Rotr
    )
}

/// Commutative int binops with an immediate variant: `c OP x` == `x OP c`,
/// so a left-side constant can fuse the same way as a right-side one.
fn comm_imm_binop(op: NumOp) -> bool {
    use NumOp::*;
    matches!(
        op,
        I32Eq
            | I32Ne
            | I64Eq
            | I64Ne
            | I32Add
            | I64Add
            | I32And
            | I64And
            | I32Or
            | I64Or
            | I32Xor
            | I64Xor
    )
}

/// Fold `c1 OP c2` at compile time for the trapless int binops (div/rem are
/// excluded: a zero divisor must trap at runtime). Returns (value, is_i32);
/// comparisons always produce an i32 0/1.
fn fold_const_binop(op: NumOp, a: u64, b: u64, w: bool) -> Option<(u64, bool)> {
    use NumOp::*;
    if num_op_is_w(op) != w {
        return None;
    }
    // comparisons (width-checked above) -> i32 0/1; signed i32 compares
    // reinterpret the zero-extended values as i32
    let (sa, sb): (i64, i64) = if w {
        (a as u32 as i32 as i64, b as u32 as i32 as i64)
    } else {
        (a as i64, b as i64)
    };
    let cmp = match op {
        I32Eq | I64Eq => Some(a == b),
        I32Ne | I64Ne => Some(a != b),
        I32LtS | I64LtS => Some(sa < sb),
        I32LtU | I64LtU => Some(a < b),
        I32GtS | I64GtS => Some(sa > sb),
        I32GtU | I64GtU => Some(a > b),
        I32LeS | I64LeS => Some(sa <= sb),
        I32LeU | I64LeU => Some(a <= b),
        I32GeS | I64GeS => Some(sa >= sb),
        I32GeU | I64GeU => Some(a >= b),
        _ => None,
    };
    if let Some(r) = cmp {
        return Some((r as u64, true));
    }
    if w {
        let (a, b) = (a as u32, b as u32);
        let r: u32 = match op {
            I32Add => a.wrapping_add(b),
            I32Sub => a.wrapping_sub(b),
            I32Mul => a.wrapping_mul(b),
            I32And => a & b,
            I32Or => a | b,
            I32Xor => a ^ b,
            I32Shl => a.wrapping_shl(b),
            I32ShrS => (a as i32).wrapping_shr(b) as u32,
            I32ShrU => a.wrapping_shr(b),
            I32Rotl => a.rotate_left(b),
            I32Rotr => a.rotate_right(b),
            _ => return None,
        };
        Some((r as u64, true))
    } else {
        let r: u64 = match op {
            I64Add => a.wrapping_add(b),
            I64Sub => a.wrapping_sub(b),
            I64Mul => a.wrapping_mul(b),
            I64And => a & b,
            I64Or => a | b,
            I64Xor => a ^ b,
            I64Shl => a.wrapping_shl(b as u32),
            I64ShrS => (a as i64).wrapping_shr(b as u32) as u64,
            I64ShrU => a.wrapping_shr(b as u32),
            I64Rotl => a.rotate_left(b as u32),
            I64Rotr => a.rotate_right(b as u32),
            _ => return None,
        };
        Some((r, false))
    }
}

/// Does `instr` push exactly one int-kind value and pop nothing?
fn single_int_push<B: JITBackend>(cx: &Cx<'_, B>, instr: &Instr) -> bool {
    match instr {
        Instr::LocalGet(i) => Kind::of(cx.local_ty(*i)) == Kind::Int,
        Instr::GlobalGet(i) => Kind::of(crate::bytecode::global_valtype(cx.m, *i)) == Kind::Int,
        _ => false,
    }
}

/// Val discriminant for a slot tag (pinned by interp's layout test).
fn tag_of(ty: ValType) -> u32 {
    match ty {
        ValType::I32 => 0,
        ValType::I64 => 1,
        ValType::F32 => 2,
        ValType::F64 => 3,
        ValType::FuncRef => 4,
        ValType::ExternRef => 5,
    }
}

/// Where a windowed value currently lives.
#[derive(Clone, Copy)]
enum Loc<R> {
    X(R),
    D(R),
    /// not in the window (operand stack deeper than the window): memory slot
    Mem(u32),
}

/// Per-function compiler state: emitter + register window.
struct Cx<'a, B: JITBackend> {
    m: &'a Module,
    f: &'a Func,
    lay: &'a FuncLayout,
    be: B,
    nlocals: u32,
    /// window slot i caches operand depth int_win[i] (-1 = free)
    int_win: [i32; WINDOW],
    fp_win: [i32; WINDOW],
    depth: u32,
    pc: usize,
    bte: &'a [BrTableEntry],
    br_tables: &'a [(usize, (usize, u32))], // pc -> (bte offset, n)
    trap_fixups: Vec<usize>,
    end_fixups: Vec<usize>,
    /// native-branch fixups: (fixup id, target pc) patched once all block
    /// body offsets are known
    br_fixups: Vec<(usize, u32)>,
    /// word offset of this block's body (after prologue+reload) — native
    /// branch targets land here, skipping the prologue (SP stays balanced)
    /// and the reload (the branch site leaves the window canonical)
    body_start: usize,
    /// function has float operands crossing block boundaries -> save fp window
    uses_fp: bool,
    /// window slot assignment matches the canonical post-reload layout (no
    /// spill since the last flush/reload); then native branch sites need no
    /// code to hand the window to the target block
    win_clean: bool,
}

/// byte offset of slot `c`'s payload from FRAME_PTR, if directly encodable.
fn payload_off(c: u32) -> Option<u32> {
    let o = ((c as u64) << VAL_SIZE_SHIFT) + L::VAL_PAYLOAD_OFF as u64;
    if o <= LDST_IMM_MAX as u64 {
        Some(o as u32)
    } else {
        None
    }
}

/// byte offset of slot `c`'s tag from FRAME_PTR, if directly encodable.
fn tag_off(c: u32) -> Option<u32> {
    let o = (c as u64) << VAL_SIZE_SHIFT;
    if o <= LDST_IMM_MAX as u64 {
        Some(o as u32)
    } else {
        None
    }
}

impl<'a, B: JITBackend> Cx<'a, B> {
    fn win_loc(&self, d: u32) -> Option<Loc<B::Reg>> {
        for i in 0..WINDOW {
            if self.int_win[i] == d as i32 {
                return Some(Loc::X(B::win_x(i)));
            }
            if self.fp_win[i] == d as i32 {
                return Some(Loc::D(B::win_d(i)));
            }
        }
        None
    }

    /// FRAME_PTR = stack.ptr + frame_base * VAL_SIZE (cached local-slot-0
    /// address); must be re-emitted after anything that may realloc the stack
    fn refresh_frame_ptr(&mut self) {
        let be = &mut self.be;
        be.ldr_x(B::SCRATCH_A, B::VM, (L::VM_STACK + L::STACK_PTR) as u32);
        be.add_shifted(
            B::FRAME_PTR,
            B::SCRATCH_A,
            B::FRAME_BASE,
            VAL_SIZE_SHIFT,
            false,
        );
    }

    /// address of stack slot `c` (c = local index, or nlocals + operand
    /// depth) into SCRATCH_A via the cached FRAME_PTR
    fn slot_addr(&mut self, c: u32) {
        let off = (c as u64) << VAL_SIZE_SHIFT;
        let be = &mut self.be;
        if off <= LDST_IMM_MAX as u64 {
            be.add_imm(B::SCRATCH_A, B::FRAME_PTR, off as u32, false);
        } else {
            be.mov_imm(B::SCRATCH_B, off);
            be.add(B::SCRATCH_A, B::FRAME_PTR, B::SCRATCH_B, false);
        }
    }

    /// store int reg `r` into slot c's payload
    fn str_slot_x(&mut self, c: u32, r: B::Reg) {
        match payload_off(c) {
            Some(off) => self.be.str_x(r, B::FRAME_PTR, off),
            None => {
                self.slot_addr(c);
                self.be.str_x(r, B::SCRATCH_A, L::VAL_PAYLOAD_OFF as u32);
            }
        }
    }

    /// store fp reg `r` into slot c's payload
    fn str_slot_d(&mut self, c: u32, r: B::Reg) {
        match payload_off(c) {
            Some(off) => self.be.str_d(r, B::FRAME_PTR, off),
            None => {
                self.slot_addr(c);
                self.be.str_d(r, B::SCRATCH_A, L::VAL_PAYLOAD_OFF as u32);
            }
        }
    }

    /// store 32-bit reg `r` into slot c's tag
    fn str_slot_tag(&mut self, c: u32, r: B::Reg) {
        match tag_off(c) {
            Some(off) => self.be.str_w(r, B::FRAME_PTR, off),
            None => {
                self.slot_addr(c);
                self.be.str_w(r, B::SCRATCH_A, L::VAL_TAG_OFF as u32);
            }
        }
    }

    /// load slot c's payload into int reg `r`
    fn ldr_slot_x(&mut self, c: u32, r: B::Reg) {
        match payload_off(c) {
            Some(off) => self.be.ldr_x(r, B::FRAME_PTR, off),
            None => {
                self.slot_addr(c);
                self.be.ldr_x(r, B::SCRATCH_A, L::VAL_PAYLOAD_OFF as u32);
            }
        }
    }

    /// load slot c's payload into fp reg `r`
    fn ldr_slot_d(&mut self, c: u32, r: B::Reg) {
        match payload_off(c) {
            Some(off) => self.be.ldr_d(r, B::FRAME_PTR, off),
            None => {
                self.slot_addr(c);
                self.be.ldr_d(r, B::SCRATCH_A, L::VAL_PAYLOAD_OFF as u32);
            }
        }
    }

    /// spill operand depth d from its window reg to its stack slot (tag +
    /// payload), freeing the reg
    fn spill(&mut self, d: u32) {
        let loc = match self.win_loc(d) {
            Some(l) => l,
            None => return,
        };
        let ty = self
            .lay
            .types
            .get(self.pc)
            .and_then(|t| t.get(d as usize))
            .copied()
            .unwrap_or(ValType::I32);
        let c = self.nlocals + d;
        match loc {
            Loc::X(r) => self.str_slot_x(c, r),
            Loc::D(r) => self.str_slot_d(c, r),
            Loc::Mem(_) => {}
        }
        self.be.mov_imm_w(B::SCRATCH_B, tag_of(ty));
        self.str_slot_tag(c, B::SCRATCH_B);
        self.win_clean = false;
        for i in 0..WINDOW {
            if self.int_win[i] == d as i32 {
                self.int_win[i] = -1;
            }
            if self.fp_win[i] == d as i32 {
                self.fp_win[i] = -1;
            }
        }
    }

    /// spill all window regs back to their stack slots and empty the window
    /// (stack.len is NOT written here — see flush_len)
    fn flush(&mut self) {
        let ds: Vec<u32> = self
            .int_win
            .iter()
            .chain(self.fp_win.iter())
            .filter(|d| **d >= 0)
            .map(|d| *d as u32)
            .collect();
        for d in ds {
            self.spill(d);
        }
        self.win_clean = true; // empty window == canonical layout
    }

    /// flush + write stack.len: required before every helper that reads the
    /// stack (calls, exec_slow, br_stack/br_table/ret) and before returning
    /// to the runner at function level
    fn flush_len(&mut self) {
        self.flush();
        self.emit_store_len();
    }

    /// load the top min(depth, WINDOW) operands of block-entry pc into the
    /// window, in canonical slot order
    fn reload(&mut self, pc: usize) {
        self.int_win = [-1; WINDOW];
        self.fp_win = [-1; WINDOW];
        self.win_clean = true;
        self.depth = self.lay.depth[pc];
        let d0 = self.depth;
        let n = d0.min(WINDOW as u32);
        for i in 0..n {
            let d = if d0 >= WINDOW as u32 {
                d0 - WINDOW as u32 + i
            } else {
                i
            };
            let ty = self.lay.types[pc][d as usize];
            let c = self.nlocals + d;
            match Kind::of(ty) {
                Kind::Float => {
                    let j = self.fp_win.iter().position(|x| *x == -1).unwrap();
                    let r = B::win_d(j);
                    self.ldr_slot_d(c, r);
                    self.fp_win[j] = d as i32;
                }
                _ => {
                    let j = self.int_win.iter().position(|x| *x == -1).unwrap();
                    let r = B::win_x(j);
                    self.ldr_slot_x(c, r);
                    self.int_win[j] = d as i32;
                }
            }
        }
    }

    /// Hand the window to a natively-branched-to block `target`: when the
    /// window is clean it already matches the target's canonical layout, so
    /// only dead entries (depth >= target depth) are dropped — no code. When
    /// dirty, spill everything and reload the target's window inline.
    fn native_br_window(&mut self, target: usize) {
        let dt = self.lay.depth[target];
        if self.win_clean && dt <= self.depth {
            // window holds the top min(depth, WINDOW) depths in canonical
            // order; spill the entries at depths >= dt (they may still be
            // live as the target's block results, e.g. a Jmp to an End
            // whose layout depth is smaller) so memory stays consistent
            let dti = dt as i32;
            for i in 0..WINDOW {
                if self.int_win[i] >= dti {
                    let d = self.int_win[i] as u32;
                    self.spill(d);
                }
                if self.fp_win[i] >= dti {
                    let d = self.fp_win[i] as u32;
                    self.spill(d);
                }
            }
            self.win_clean = true;
        } else {
            self.flush();
            self.reload(target);
        }
    }

    /// allocate a window reg for `kind`, spilling the oldest entry of that
    /// kind if all are busy
    fn alloc(&mut self, kind: Kind) -> Loc<B::Reg> {
        let fp = kind == Kind::Float;
        let win: &mut [i32; WINDOW] = if fp {
            &mut self.fp_win
        } else {
            &mut self.int_win
        };
        let j = match win.iter().position(|x| *x == -1) {
            Some(j) => j,
            None => {
                let j = win
                    .iter()
                    .enumerate()
                    .filter(|(_, d)| **d >= 0)
                    .min_by_key(|(_, d)| *d)
                    .map(|(j, _)| j)
                    .unwrap();
                let d = win[j] as u32;
                self.spill(d);
                j
            }
        };
        if fp {
            Loc::D(B::win_d(j))
        } else {
            Loc::X(B::win_x(j))
        }
    }

    /// store stack.len = frame.base + nlocals + depth, deferred from push/pop;
    /// exact at every helper (all are preceded by flush())
    fn emit_store_len(&mut self) {
        let be = &mut self.be;
        be.mov_imm(B::SCRATCH_A, (self.nlocals + self.depth) as u64);
        be.add_shifted(B::SCRATCH_A, B::FRAME_BASE, B::SCRATCH_A, 0, false);
        be.str_x(B::SCRATCH_A, B::VM, (L::VM_STACK + L::STACK_LEN) as u32);
    }

    /// grow once per block so all spill slots fit in cap; replaces the
    /// per-push len==cap check. O(log), cold (deep stacks).
    fn emit_block_grow(&mut self, start: usize, end: usize) {
        let n = self.lay.depth.len();
        let mut maxd = self.lay.depth[start..end]
            .iter()
            .copied()
            .max()
            .unwrap_or(0);
        if end < n {
            maxd = maxd.max(self.lay.depth[end]);
        }
        let needed = self.nlocals + maxd + 1 + WINDOW as u32;
        let be = &mut self.be;
        let loop_at = be.pc();
        be.ldr_x(B::SCRATCH_A, B::VM, (L::VM_STACK + L::STACK_CAP) as u32);
        be.mov_imm(B::SCRATCH_B, needed as u64);
        be.add_shifted(B::SCRATCH_B, B::FRAME_BASE, B::SCRATCH_B, 0, false);
        be.cmp(B::SCRATCH_A, B::SCRATCH_B, false);
        let done = be.b_cond_fix(Cond::Hs); // cap >= base+needed -> done
        be.mov(B::arg(0), B::VM);
        be.call_helper(haddr!(jh_stack_grow as unsafe extern "C" fn(*mut Vm)));
        let back = be.b_fix();
        be.patch_fix(back, loop_at);
        let here = be.pc();
        be.patch_fix(done, here);
    }

    /// push a value staged in `stage` (INT_STAGE for int/ref, FP_STAGE for
    /// float, or an existing window reg for tee) — evicts the window bottom
    /// when full
    fn push_val(&mut self, stage: Loc<B::Reg>, ty: ValType) {
        let d = self.depth;
        if d >= WINDOW as u32 {
            self.spill(d - WINDOW as u32);
        }
        let loc = self.alloc(Kind::of(ty));
        match (loc, stage) {
            (Loc::X(r), Loc::X(s)) => {
                if r != s {
                    self.be.mov(r, s);
                }
            }
            (Loc::D(r), Loc::D(s)) => {
                if r != s {
                    self.be.fmov_dd(r, s);
                }
            }
            (Loc::X(r), Loc::Mem(_)) => self.be.mov(r, B::INT_STAGE),
            (Loc::D(r), Loc::Mem(_)) => self.be.fmov_dd(r, B::FP_STAGE),
            _ => unreachable!("kind mismatch"),
        }
        match loc {
            Loc::X(r) => self.int_win[B::int_win_idx(r)] = d as i32,
            Loc::D(r) => self.fp_win[B::fp_win_idx(r)] = d as i32,
            Loc::Mem(_) => unreachable!(),
        }
        self.depth += 1;
    }

    /// pop the top; Mem if it was spilled (stack deeper than the window)
    fn pop(&mut self) -> (Loc<B::Reg>, ValType) {
        let d = self.depth - 1;
        let ty = self.lay.types[self.pc]
            .get(d as usize)
            .copied()
            .unwrap_or(ValType::I32);
        let loc = self.win_loc(d).unwrap_or(Loc::Mem(d));
        for i in 0..WINDOW {
            if self.int_win[i] == d as i32 {
                self.int_win[i] = -1;
            }
            if self.fp_win[i] == d as i32 {
                self.fp_win[i] = -1;
            }
        }
        self.depth = d;
        (loc, ty)
    }

    /// materialize a loc into a concrete register (loads into `scratch` from
    /// memory if needed)
    fn loc_to_reg(&mut self, loc: Loc<B::Reg>, scratch: B::Reg) -> B::Reg {
        match loc {
            Loc::X(r) | Loc::D(r) => r,
            Loc::Mem(d) => {
                self.slot_addr(self.nlocals + d);
                self.be
                    .ldr_x(scratch, B::SCRATCH_A, L::VAL_PAYLOAD_OFF as u32);
                scratch
            }
        }
    }

    /// materialize a float loc into a D reg. Loc::X here only in dead
    /// polymorphic code; bits moved as-is (never executed).
    fn loc_to_d(&mut self, loc: Loc<B::Reg>, scratch: B::Reg) -> B::Reg {
        match loc {
            Loc::D(r) => r,
            Loc::Mem(d) => {
                self.slot_addr(self.nlocals + d);
                self.be
                    .ldr_d(scratch, B::SCRATCH_A, L::VAL_PAYLOAD_OFF as u32);
                scratch
            }
            Loc::X(r) => {
                self.be.fmov_xf(scratch, r, true, true); // bit move
                scratch
            }
        }
    }

    /// materialize a popped loc into a concrete register of the right kind
    /// (int/ref -> INT_STAGE, float -> FP_STAGE), loading from memory if needed
    fn mat(&mut self, loc: Loc<B::Reg>, ty: ValType) -> B::Reg {
        match Kind::of(ty) {
            Kind::Float => self.loc_to_d(loc, B::FP_STAGE),
            _ => self.loc_to_reg(loc, B::INT_STAGE),
        }
    }

    fn store_pc(&mut self, pc: usize) {
        self.be.ldr_x(B::SCRATCH_A, B::VM, L::VM_CUR as u32);
        self.be.mov_imm(B::INT_STAGE, pc as u64);
        self.be
            .str_x(B::INT_STAGE, B::SCRATCH_A, L::FRAME_PC as u32);
    }

    /// set RET0 = trap ordinal+1; the following conditional branch to the
    /// trap path carries the code in RET0
    fn inline_trap(&mut self, t: Trap) {
        self.be.mov_imm(B::RET0, trap_ordinal(t) as u64 + 1);
    }

    /// after a helper that returns trap ordinal+1 in RET0: branch to trap path
    fn trap_check(&mut self) {
        let fx = self.be.cb_fix(B::RET0, true, false);
        self.trap_fixups.push(fx);
    }

    fn exec_slow(&mut self, pc: usize) {
        self.flush_len();
        self.be.mov(B::arg(0), B::VM);
        self.be.mov_imm_w(B::arg(1), pc as u32);
        self.be.call_helper(haddr!(
            jh_exec_slow as unsafe extern "C" fn(*mut Vm, u32) -> u64
        ));
        self.trap_check();
        self.pc = pc + 1;
        self.refresh_frame_ptr(); // exec_slow may have grown the stack
        self.reload(pc + 1);
    }

    fn local_ty(&self, i: u32) -> ValType {
        let np = self.f.params.len() as u32;
        if i < np {
            self.f.params[i as usize]
        } else {
            self.f.locals[(i - np) as usize]
        }
    }

    /// store reg `r` (payload only) into local slot `i`
    fn store_local(&mut self, i: u32, r: B::Reg, ty: ValType) {
        match Kind::of(ty) {
            Kind::Float => self.str_slot_d(i, r),
            _ => self.str_slot_x(i, r),
        }
    }

    /// inline bounds check: addr (zero-ext i32) in MEM_ADDR + static offset +
    /// size; OOB -> block trap path. Leaves mem base+ea in INT_STAGE.
    fn emit_mem_check(&mut self, offset: u64, size: u8) {
        self.mem_ptrs(); // INT_STAGE=mem base, SCRATCH_C=mem len
        let ea = if offset == 0 {
            B::MEM_ADDR
        } else {
            self.be.mov_imm(B::EA, offset);
            self.be.add(B::EA, B::MEM_ADDR, B::EA, false);
            B::EA
        };
        self.be.add_imm(B::SCRATCH_B, ea, size as u32, false); // end
        self.be.cmp(B::SCRATCH_B, B::SCRATCH_C, false);
        self.inline_trap(Trap::OutOfBoundsMemory);
        let fx = self.be.b_cond_fix(Cond::Hi); // end > len (unsigned) -> trap
        self.trap_fixups.push(fx);
        self.be.add(B::INT_STAGE, B::INT_STAGE, ea, false); // mem base + ea
    }

    /// instance into SCRATCH_A, mem base into INT_STAGE, mem len into SCRATCH_C
    /// (mem0_ptr now points at the shared MemView, so grows by any instance
    /// aliasing the memory are picked up: view -> ptr/len)
    fn mem_ptrs(&mut self) {
        self.be.ldr_x(B::SCRATCH_A, B::VM, L::VM_CUR as u32);
        self.be
            .ldr_x(B::SCRATCH_A, B::SCRATCH_A, L::FRAME_INST as u32);
        self.be
            .ldr_x(B::SCRATCH_A, B::SCRATCH_A, L::INST_MEM_PTR as u32);
        self.be
            .ldr_x(B::SCRATCH_C, B::SCRATCH_A, L::MEM_VIEW_LEN as u32);
        self.be
            .ldr_x(B::INT_STAGE, B::SCRATCH_A, L::MEM_VIEW_PTR as u32);
    }

    /// globals base pointer into SCRATCH_B
    fn globals_ptr(&mut self) {
        self.be.ldr_x(B::SCRATCH_A, B::VM, L::VM_CUR as u32);
        self.be
            .ldr_x(B::SCRATCH_A, B::SCRATCH_A, L::FRAME_INST as u32);
        self.be
            .ldr_x(B::SCRATCH_B, B::SCRATCH_A, L::INST_GLOBALS as u32);
    }

    /// LocalGet body (also called by the left-const peephole, where the
    /// preceding const is not pushed and `pc`/`depth` are off by one)
    fn compile_local_get(&mut self, i: u32) {
        let ty = self.local_ty(i);
        let loc = self.alloc(Kind::of(ty));
        match loc {
            Loc::X(r) => self.ldr_slot_x(i, r),
            Loc::D(r) => self.ldr_slot_d(i, r),
            Loc::Mem(_) => unreachable!(),
        }
        self.push_val(loc, ty);
    }

    /// Global cell into SCRATCH_A: globals_ptr is an array of *mut Global
    /// (globals are Rc'd so imports can alias another instance's global).
    fn global_cell(&mut self, i: u32) {
        self.globals_ptr();
        self.be.ldr_x(
            B::SCRATCH_A,
            B::SCRATCH_B,
            (i as usize * L::GLOBAL_PTR_SIZE) as u32,
        );
    }

    /// GlobalGet body (see [`Self::compile_local_get`])
    fn compile_global_get(&mut self, i: u32) {
        let ty = crate::bytecode::global_valtype(self.m, i);
        self.global_cell(i);
        let off = (L::GLOBAL_VAL + L::VAL_PAYLOAD_OFF) as u32;
        match Kind::of(ty) {
            Kind::Float => {
                self.be.ldr_d(B::FP_STAGE, B::SCRATCH_A, off);
                self.push_val(Loc::D(B::FP_STAGE), ty);
            }
            _ => {
                self.be.ldr_x(B::INT_STAGE, B::SCRATCH_A, off);
                self.push_val(Loc::X(B::INT_STAGE), ty);
            }
        }
    }

    fn compile_op(&mut self, pc: usize, instr: &Instr) {
        self.pc = pc;
        debug_assert_eq!(self.depth, self.lay.depth[pc]);
        match instr {
            Instr::LocalGet(i) => self.compile_local_get(*i),
            Instr::LocalSet(i) => {
                let (loc, ty) = self.pop();
                let r = self.mat(loc, ty);
                self.store_local(*i, r, ty);
            }
            Instr::LocalTee(i) => {
                let ty = self.local_ty(*i);
                let (loc, _) = self.pop();
                let r = self.mat(loc, ty);
                self.store_local(*i, r, ty);
                let stage = match Kind::of(ty) {
                    Kind::Float => Loc::D(r),
                    _ => Loc::X(r),
                };
                self.push_val(stage, ty);
            }
            Instr::GlobalGet(i) => self.compile_global_get(*i),
            Instr::GlobalSet(i) => {
                let (loc, _) = self.pop();
                self.global_cell(*i);
                let off = (L::GLOBAL_VAL + L::VAL_PAYLOAD_OFF) as u32;
                match loc {
                    Loc::X(r) => self.be.str_x(r, B::SCRATCH_A, off),
                    Loc::D(r) => self.be.str_d(r, B::SCRATCH_A, off),
                    Loc::Mem(_) => unreachable!(),
                }
            }
            Instr::I32Const(v) => {
                self.be.mov_imm_w(B::INT_STAGE, *v as u32);
                self.push_val(Loc::X(B::INT_STAGE), ValType::I32);
            }
            Instr::I64Const(v) => {
                self.be.mov_imm(B::INT_STAGE, *v as u64);
                self.push_val(Loc::X(B::INT_STAGE), ValType::I64);
            }
            Instr::F32Const(b) => {
                self.be.mov_imm_w(B::INT_STAGE, *b);
                self.be.fmov_xf(B::FP_STAGE, B::INT_STAGE, true, false);
                self.push_val(Loc::D(B::FP_STAGE), ValType::F32);
            }
            Instr::F64Const(b) => {
                self.be.mov_imm(B::INT_STAGE, *b);
                self.be.fmov_xf(B::FP_STAGE, B::INT_STAGE, true, true);
                self.push_val(Loc::D(B::FP_STAGE), ValType::F64);
            }
            Instr::Drop => {
                self.pop();
            }
            Instr::Select => {
                let ty = self
                    .depth
                    .checked_sub(3)
                    .and_then(|i| self.lay.types[pc].get(i as usize))
                    .copied()
                    .unwrap_or(ValType::I32);
                if Kind::of(ty) == Kind::Float {
                    let (c, _) = self.pop();
                    let (b, _) = self.pop();
                    let (a, _) = self.pop();
                    let rc = self.loc_to_reg(c, B::MEM_ADDR);
                    if rc != B::MEM_ADDR {
                        self.be.mov_w(B::MEM_ADDR, rc);
                    }
                    let rb = self.loc_to_d(b, B::FP_SCRATCH_A);
                    let ra = self.loc_to_d(a, B::FP_SCRATCH_B);
                    self.be.cmp(B::MEM_ADDR, B::ZR, true);
                    self.be
                        .fcsel(B::FP_STAGE, ra, rb, Cond::Ne, ty == ValType::F64); // c != 0 -> a
                    self.push_val(Loc::D(B::FP_STAGE), ty);
                    return;
                }
                let (c, _) = self.pop();
                let (b, _) = self.pop();
                let (a, _) = self.pop();
                let rc = self.loc_to_reg(c, B::MEM_ADDR);
                if rc != B::MEM_ADDR {
                    self.be.mov_w(B::MEM_ADDR, rc);
                }
                let ra = self.loc_to_reg(a, B::INT_STAGE);
                let rb = self.loc_to_reg(b, B::SCRATCH_C);
                self.be.cmp(B::MEM_ADDR, B::ZR, true);
                self.be.csel(ra, ra, rb, Cond::Ne, true); // c != 0 -> a
                if ra != B::INT_STAGE {
                    self.be.mov(B::INT_STAGE, ra);
                }
                self.push_val(Loc::X(B::INT_STAGE), ty);
            }
            Instr::Load {
                ty,
                size,
                signed,
                offset,
            } => self.compile_load(*ty, *size, *signed, *offset),
            Instr::Store { ty, size, offset } => self.compile_store(*ty, *size, *offset),
            Instr::MemorySize => {
                self.mem_ptrs();
                self.be
                    .lsr_imm(B::INT_STAGE, B::SCRATCH_C, WASM_PAGE_SHIFT, false); // pages = len/64KiB
                self.push_val(Loc::X(B::INT_STAGE), ValType::I32);
            }
            Instr::Num(op) => self.compile_num(pc, *op),
            _ => self.exec_slow(pc),
        }
    }

    fn compile_load(&mut self, ty: ValType, size: u8, signed: bool, offset: u64) {
        let (aloc, _) = self.pop();
        let a = self.loc_to_reg(aloc, B::MEM_ADDR);
        self.be.mov_w(B::MEM_ADDR, a); // zero-extend i32 address
        self.emit_mem_check(offset, size);
        match (ty, size, signed) {
            (ValType::I64, 8, _) => self.be.ldr_x(B::INT_STAGE, B::INT_STAGE, 0),
            (ValType::F64, 8, _) => self.be.ldr_d(B::FP_STAGE, B::INT_STAGE, 0),
            (ValType::I32, 4, true) => self.be.ldrsw(B::INT_STAGE, B::INT_STAGE, 0),
            (ValType::I32, 4, false) => self.be.ldr_w(B::INT_STAGE, B::INT_STAGE, 0),
            (ValType::F32, 4, _) => self.be.ldr_w(B::INT_STAGE, B::INT_STAGE, 0),
            (ValType::I32, 2, true) | (ValType::I64, 2, true) => {
                self.be.ldrsh_x(B::INT_STAGE, B::INT_STAGE, 0)
            }
            (ValType::I32, 2, false) | (ValType::I64, 2, false) => {
                self.be.ldrh(B::INT_STAGE, B::INT_STAGE, 0)
            }
            (ValType::I32, 1, true) | (ValType::I64, 1, true) => {
                self.be.ldrsb_x(B::INT_STAGE, B::INT_STAGE, 0)
            }
            (ValType::I32, 1, false) | (ValType::I64, 1, false) => {
                self.be.ldrb(B::INT_STAGE, B::INT_STAGE, 0)
            }
            (ValType::I64, 4, true) => self.be.ldrsw(B::INT_STAGE, B::INT_STAGE, 0),
            (ValType::I64, 4, false) => self.be.ldr_w(B::INT_STAGE, B::INT_STAGE, 0),
            _ => unreachable!("bad load"),
        }
        match ty {
            ValType::F32 => {
                self.be.fmov_xf(B::FP_STAGE, B::INT_STAGE, true, false);
                self.push_val(Loc::D(B::FP_STAGE), ValType::F32);
            }
            ValType::F64 => self.push_val(Loc::D(B::FP_STAGE), ValType::F64),
            _ => self.push_val(Loc::X(B::INT_STAGE), ty),
        }
    }

    fn compile_store(&mut self, ty: ValType, size: u8, offset: u64) {
        let (vloc, vty) = self.pop();
        let (aloc, _) = self.pop();
        let a = self.loc_to_reg(aloc, B::MEM_ADDR);
        self.be.mov_w(B::MEM_ADDR, a); // zero-extend i32 address
                                       // value: keep D regs as-is; int values (incl. memory-resident) into SCRATCH_D
        let v = match vloc {
            Loc::D(r) => r,
            other => {
                if Kind::of(vty) == Kind::Float {
                    self.loc_to_d(other, B::FP_STAGE) // Loc::Mem -> ldr_d
                } else {
                    let r = self.loc_to_reg(other, B::SCRATCH_D);
                    if r != B::SCRATCH_D {
                        self.be.mov(B::SCRATCH_D, r);
                    }
                    B::SCRATCH_D
                }
            }
        };
        self.emit_mem_check(offset, size);
        match (ty, size) {
            (ValType::F64, 8) => self.be.str_d(v, B::INT_STAGE, 0),
            (ValType::F32, 4) => self.be.str_s(v, B::INT_STAGE, 0),
            (_, 8) => self.be.str_x(B::SCRATCH_D, B::INT_STAGE, 0),
            (_, 4) => self.be.str_w(B::SCRATCH_D, B::INT_STAGE, 0),
            (_, 2) => self.be.strh(B::SCRATCH_D, B::INT_STAGE, 0),
            (_, 1) => self.be.strb(B::SCRATCH_D, B::INT_STAGE, 0),
            _ => unreachable!("bad store"),
        }
    }

    /// Native FP ops + conversions; false for int ops (int path continues)
    fn compile_fp(&mut self, op: NumOp) -> bool {
        use NumOp::*;
        if matches!(
            op,
            F32Eq
                | F32Ne
                | F32Lt
                | F32Gt
                | F32Le
                | F32Ge
                | F64Eq
                | F64Ne
                | F64Lt
                | F64Gt
                | F64Le
                | F64Ge
        ) {
            let d = matches!(op, F64Eq | F64Ne | F64Lt | F64Gt | F64Le | F64Ge);
            let rel = match op {
                F32Eq | F64Eq => FRel::Eq,
                F32Ne | F64Ne => FRel::Ne,
                F32Lt | F64Lt => FRel::Lt,
                F32Gt | F64Gt => FRel::Gt,
                F32Le | F64Le => FRel::Le,
                F32Ge | F64Ge => FRel::Ge,
                _ => unreachable!(),
            };
            let (b, _) = self.pop();
            let (a, _) = self.pop();
            let rb = self.loc_to_d(b, B::FP_SCRATCH_A);
            let ra = self.loc_to_d(a, B::FP_SCRATCH_B);
            self.be.fcmp_rel(B::INT_STAGE, ra, rb, rel, d);
            self.push_val(Loc::X(B::INT_STAGE), ValType::I32);
            return true;
        }
        match op {
            // fabs/fneg are bit ops; frint* = wasm rounding (p=ceil,m=floor,z=trunc,n=nearest)
            F32Abs | F64Abs | F32Neg | F64Neg | F32Ceil | F64Ceil | F32Floor | F64Floor
            | F32Trunc | F64Trunc | F32Nearest | F64Nearest | F32Sqrt | F64Sqrt => {
                let d = matches!(
                    op,
                    F64Abs | F64Neg | F64Ceil | F64Floor | F64Trunc | F64Nearest | F64Sqrt
                );
                let (a, _) = self.pop();
                let ra = self.loc_to_d(a, B::FP_SCRATCH_A);
                match op {
                    F32Abs | F64Abs => self.be.fabs(ra, ra, d),
                    F32Neg | F64Neg => self.be.fneg(ra, ra, d),
                    F32Ceil | F64Ceil => self.be.frintp(ra, ra, d),
                    F32Floor | F64Floor => self.be.frintm(ra, ra, d),
                    F32Trunc | F64Trunc => self.be.frintz(ra, ra, d),
                    F32Nearest | F64Nearest => self.be.frintn(ra, ra, d),
                    F32Sqrt | F64Sqrt => self.be.fsqrt(ra, ra, d),
                    _ => unreachable!(),
                }
                self.push_val(Loc::D(ra), if d { ValType::F64 } else { ValType::F32 });
                true
            }
            // float binary
            F32Add | F64Add | F32Sub | F64Sub | F32Mul | F64Mul | F32Div | F64Div | F32Min
            | F64Min | F32Max | F64Max | F32Copysign | F64Copysign => {
                let d = matches!(
                    op,
                    F64Add | F64Sub | F64Mul | F64Div | F64Min | F64Max | F64Copysign
                );
                let (b, _) = self.pop();
                let (a, _) = self.pop();
                let rb = self.loc_to_d(b, B::FP_SCRATCH_A);
                let ra = self.loc_to_d(a, B::FP_SCRATCH_B);
                match op {
                    F32Add | F64Add => self.be.fadd(ra, ra, rb, d),
                    F32Sub | F64Sub => self.be.fsub(ra, ra, rb, d),
                    F32Mul | F64Mul => self.be.fmul(ra, ra, rb, d),
                    F32Div | F64Div => self.be.fdiv(ra, ra, rb, d),
                    F32Min | F64Min => self.be.fmin(ra, ra, rb, d),
                    F32Max | F64Max => self.be.fmax(ra, ra, rb, d),
                    F32Copysign | F64Copysign => {
                        // |a| with the sign of b: fabs/fneg are bit ops, then
                        // fcsel on b's sign bit (mi = sign set)
                        self.be.fabs(B::FP_STAGE, ra, d);
                        self.be.fneg(B::FP_SCRATCH_A, B::FP_STAGE, d);
                        self.be.fmov_xf(B::SCRATCH_C, rb, false, d);
                        // sign bit is bit 31 for f32 (32-bit move zero-extends), bit 63 for f64
                        self.be.cmp(B::SCRATCH_C, B::ZR, !d);
                        self.be.fcsel(ra, B::FP_SCRATCH_A, B::FP_STAGE, Cond::Mi, d);
                    }
                    _ => unreachable!(),
                }
                self.push_val(Loc::D(ra), if d { ValType::F64 } else { ValType::F32 });
                true
            }
            // int -> float (exact IEEE convert, never traps, never NaN)
            F32ConvertI32S | F32ConvertI32U | F32ConvertI64S | F32ConvertI64U | F64ConvertI32S
            | F64ConvertI32U | F64ConvertI64S | F64ConvertI64U => {
                let dst_d = matches!(
                    op,
                    F64ConvertI32S | F64ConvertI32U | F64ConvertI64S | F64ConvertI64U
                );
                let src_x = matches!(
                    op,
                    F32ConvertI64S | F32ConvertI64U | F64ConvertI64S | F64ConvertI64U
                );
                let unsigned = matches!(
                    op,
                    F32ConvertI32U | F32ConvertI64U | F64ConvertI32U | F64ConvertI64U
                );
                let (a, _) = self.pop();
                let ra = self.loc_to_reg(a, B::INT_STAGE);
                self.be.scvtf(B::FP_STAGE, ra, src_x, dst_d, unsigned);
                self.push_val(
                    Loc::D(B::FP_STAGE),
                    if dst_d { ValType::F64 } else { ValType::F32 },
                );
                true
            }
            // trapping float->int: NaN->invalid conversion, out of [lo,hi)->overflow;
            // the convert only sees in-range values
            I32TruncF32S | I32TruncF32U | I32TruncF64S | I32TruncF64U | I64TruncF32S
            | I64TruncF32U | I64TruncF64S | I64TruncF64U => {
                let src_d = matches!(
                    op,
                    I32TruncF64S | I32TruncF64U | I64TruncF64S | I64TruncF64U
                );
                let dst_x = matches!(
                    op,
                    I64TruncF32S | I64TruncF32U | I64TruncF64S | I64TruncF64U
                );
                let unsigned = matches!(
                    op,
                    I32TruncF32U | I32TruncF64U | I64TruncF32U | I64TruncF64U
                );
                let (a, _) = self.pop();
                let ra = self.loc_to_d(a, B::FP_SCRATCH_A);
                self.inline_trap(Trap::InvalidConversionToInteger);
                let fx = self.be.b_fcmp_fix(ra, ra, FRel::Nan, src_d);
                self.trap_fixups.push(fx);
                let (hi, lo, lo_rel) = trunc_bounds(src_d, dst_x, unsigned);
                self.be.mov_imm(B::SCRATCH_B, hi);
                self.be.fmov_xf(B::FP_SCRATCH_A, B::SCRATCH_B, true, src_d);
                self.inline_trap(Trap::IntegerOverflow);
                let fx = self.be.b_fcmp_fix(ra, B::FP_SCRATCH_A, FRel::Ge, src_d); // a >= hi
                self.trap_fixups.push(fx);
                self.be.mov_imm(B::SCRATCH_B, lo);
                self.be.fmov_xf(B::FP_SCRATCH_B, B::SCRATCH_B, true, src_d);
                self.inline_trap(Trap::IntegerOverflow);
                // out of range low (NaN already trapped above)
                let fx = self.be.b_fcmp_fix(ra, B::FP_SCRATCH_B, lo_rel, src_d);
                self.trap_fixups.push(fx);
                self.be
                    .fcvtfi(B::INT_STAGE, ra, src_d, dst_x, unsigned, false);
                self.push_val(
                    Loc::X(B::INT_STAGE),
                    if dst_x { ValType::I64 } else { ValType::I32 },
                );
                true
            }
            // trunc_sat: FRINTZ (toward zero) then saturating convert (NaN->0)
            I32TruncSatF32S | I32TruncSatF32U | I32TruncSatF64S | I32TruncSatF64U
            | I64TruncSatF32S | I64TruncSatF32U | I64TruncSatF64S | I64TruncSatF64U => {
                let src_d = matches!(
                    op,
                    I32TruncSatF64S | I32TruncSatF64U | I64TruncSatF64S | I64TruncSatF64U
                );
                let dst_x = matches!(
                    op,
                    I64TruncSatF32S | I64TruncSatF32U | I64TruncSatF64S | I64TruncSatF64U
                );
                let unsigned = matches!(
                    op,
                    I32TruncSatF32U | I32TruncSatF64U | I64TruncSatF32U | I64TruncSatF64U
                );
                let (a, _) = self.pop();
                let ra = self.loc_to_d(a, B::FP_SCRATCH_A);
                self.be.frintz(ra, ra, src_d);
                self.be
                    .fcvtfi(B::INT_STAGE, ra, src_d, dst_x, unsigned, true);
                self.push_val(
                    Loc::X(B::INT_STAGE),
                    if dst_x { ValType::I64 } else { ValType::I32 },
                );
                true
            }
            // reinterpret: bit moves between int and FP regs
            I32ReinterpretF32 | I64ReinterpretF64 => {
                let d = op == I64ReinterpretF64;
                let (a, _) = self.pop();
                let ra = self.loc_to_d(a, B::FP_SCRATCH_A);
                self.be.fmov_xf(B::INT_STAGE, ra, false, d);
                self.push_val(
                    Loc::X(B::INT_STAGE),
                    if d { ValType::I64 } else { ValType::I32 },
                );
                true
            }
            F32ReinterpretI32 | F64ReinterpretI64 => {
                let d = op == F64ReinterpretI64;
                let (a, _) = self.pop();
                let ra = self.loc_to_reg(a, B::INT_STAGE);
                self.be.fmov_xf(B::FP_STAGE, ra, true, d);
                self.push_val(
                    Loc::D(B::FP_STAGE),
                    if d { ValType::F64 } else { ValType::F32 },
                );
                true
            }
            // f32 <-> f64 width conversion
            F32DemoteF64 => {
                let (a, _) = self.pop();
                let ra = self.loc_to_d(a, B::FP_SCRATCH_A);
                self.be.fcvt_pd(B::FP_STAGE, ra, false);
                self.push_val(Loc::D(B::FP_STAGE), ValType::F32);
                true
            }
            F64PromoteF32 => {
                let (a, _) = self.pop();
                let ra = self.loc_to_d(a, B::FP_SCRATCH_A);
                self.be.fcvt_pd(B::FP_STAGE, ra, true);
                self.push_val(Loc::D(B::FP_STAGE), ValType::F64);
                true
            }
            _ => false,
        }
    }

    fn compile_num(&mut self, pc: usize, op: NumOp) {
        use NumOp::*;
        if self.compile_fp(op) {
            return;
        }
        let w = matches!(
            op,
            I32Eqz
                | I32Eq
                | I32Ne
                | I32LtS
                | I32LtU
                | I32GtS
                | I32GtU
                | I32LeS
                | I32LeU
                | I32GeS
                | I32GeU
                | I32Clz
                | I32Ctz
                | I32Popcnt
                | I64Popcnt
                | I32Add
                | I32Sub
                | I32Mul
                | I32DivS
                | I32DivU
                | I32RemS
                | I32RemU
                | I32And
                | I32Or
                | I32Xor
                | I32Shl
                | I32ShrS
                | I32ShrU
                | I32Rotl
                | I32Rotr
                | I32Extend8S
                | I32Extend16S
                | I32WrapI64
                | I32TruncF32S
                | I32TruncF32U
                | I32TruncF64S
                | I32TruncF64U
                | I32ReinterpretF32
                | I32TruncSatF32S
                | I32TruncSatF32U
                | I32TruncSatF64S
                | I32TruncSatF64U
        );
        let native = matches!(
            op,
            I32Eqz
                | I32Eq
                | I32Ne
                | I32LtS
                | I32LtU
                | I32GtS
                | I32GtU
                | I32LeS
                | I32LeU
                | I32GeS
                | I32GeU
                | I64Eqz
                | I64Eq
                | I64Ne
                | I64LtS
                | I64LtU
                | I64GtS
                | I64GtU
                | I64LeS
                | I64LeU
                | I64GeS
                | I64GeU
                | I32Clz
                | I64Clz
                | I32Ctz
                | I64Ctz
                | I32Popcnt
                | I64Popcnt
                | I32Add
                | I32Sub
                | I32Mul
                | I32DivS
                | I32DivU
                | I32RemS
                | I32RemU
                | I32And
                | I32Or
                | I32Xor
                | I32Shl
                | I32ShrS
                | I32ShrU
                | I32Rotl
                | I32Rotr
                | I64Add
                | I64Sub
                | I64Mul
                | I64DivS
                | I64DivU
                | I64RemS
                | I64RemU
                | I64And
                | I64Or
                | I64Xor
                | I64Shl
                | I64ShrS
                | I64ShrU
                | I64Rotl
                | I64Rotr
                | I32Extend8S
                | I32Extend16S
                | I64Extend8S
                | I64Extend16S
                | I64Extend32S
                | I64ExtendI32S
                | I64ExtendI32U
                | I32WrapI64
        );
        if !native {
            self.exec_slow(pc);
            return;
        }
        // stage the result directly into the allocated window slot (one
        // mov at most, instead of staging through INT_STAGE and moving again)
        macro_rules! push_res {
            ($r:expr) => {{
                let loc = self.alloc(Kind::Int);
                match loc {
                    Loc::X(r2) => {
                        if $r != r2 {
                            self.be.mov(r2, $r);
                        }
                        self.int_win[B::int_win_idx(r2)] = self.depth as i32;
                        self.depth += 1;
                    }
                    _ => unreachable!("int window"),
                }
            }};
        }
        match op {
            I32Eqz | I64Eqz => {
                let (a, _) = self.pop();
                let ra = self.loc_to_reg(a, B::INT_STAGE);
                self.be.cmp(ra, B::ZR, w);
                self.be.cset(ra, Cond::Eq, w);
                push_res!(ra);
            }
            I32Clz | I64Clz => {
                let (a, _) = self.pop();
                let ra = self.loc_to_reg(a, B::INT_STAGE);
                self.be.clz(ra, ra, w);
                push_res!(ra);
            }
            I32Ctz | I64Ctz => {
                let (a, _) = self.pop();
                let ra = self.loc_to_reg(a, B::INT_STAGE);
                self.be.ctz(ra, ra, w);
                push_res!(ra);
            }
            I32Popcnt | I64Popcnt => {
                let (a, _) = self.pop();
                let ra = self.loc_to_reg(a, B::INT_STAGE);
                self.be.popcnt(ra, ra, w);
                push_res!(ra);
            }
            I32Extend8S | I32Extend16S | I64Extend8S | I64Extend16S | I64Extend32S
            | I64ExtendI32S | I64ExtendI32U | I32WrapI64 => {
                let (a, _) = self.pop();
                let ra = self.loc_to_reg(a, B::INT_STAGE);
                match op {
                    I32Extend8S => self.be.sxtb(ra, ra, true),
                    I32Extend16S => self.be.sxth(ra, ra, true),
                    I64Extend8S => self.be.sxtb(ra, ra, false),
                    I64Extend16S => self.be.sxth(ra, ra, false),
                    I64Extend32S | I64ExtendI32S => self.be.sxtw(ra, ra),
                    I64ExtendI32U | I32WrapI64 => self.be.mov_w(ra, ra), // zero-extend
                    _ => unreachable!(),
                }
                push_res!(ra);
            }
            I32DivS | I32DivU | I32RemS | I32RemU | I64DivS | I64DivU | I64RemS | I64RemU => {
                let (b, _) = self.pop();
                let (a, _) = self.pop();
                let rb = self.loc_to_reg(b, B::SCRATCH_C);
                let ra = self.loc_to_reg(a, B::INT_STAGE);
                // divide by zero -> trap
                self.inline_trap(Trap::IntegerDivideByZero);
                let fx = self.be.cb_fix(rb, false, w);
                self.trap_fixups.push(fx);
                let signed = matches!(op, I32DivS | I64DivS);
                if signed {
                    // INT_MIN / -1 -> overflow trap
                    self.be.mov_imm(
                        B::SCRATCH_B,
                        if w {
                            (-1i32) as u32 as u64
                        } else {
                            -1i64 as u64
                        },
                    );
                    self.be.cmp(rb, B::SCRATCH_B, w);
                    let skip = self.be.b_cond_fix(Cond::Ne); // divisor != -1 -> skip
                    self.be.mov_imm(
                        B::SCRATCH_D,
                        if w {
                            i32::MIN as u32 as u64
                        } else {
                            i64::MIN as u64
                        },
                    );
                    self.be.cmp(ra, B::SCRATCH_D, w);
                    self.inline_trap(Trap::IntegerOverflow);
                    let ovf = self.be.b_cond_fix(Cond::Eq); // dividend == MIN -> trap
                    self.trap_fixups.push(ovf);
                    let here = self.be.pc();
                    self.be.patch_fix(skip, here);
                }
                match op {
                    I32DivS | I64DivS => self.be.sdiv(ra, ra, rb, w),
                    I32DivU | I64DivU => self.be.udiv(ra, ra, rb, w),
                    I32RemS | I64RemS => {
                        self.be.mov(B::SCRATCH_D, ra);
                        self.be.sdiv(ra, ra, rb, w);
                        self.be.msub(ra, rb, ra, B::SCRATCH_D, w); // r = a - b*q
                    }
                    I32RemU | I64RemU => {
                        self.be.mov(B::SCRATCH_D, ra);
                        self.be.udiv(ra, ra, rb, w);
                        self.be.msub(ra, rb, ra, B::SCRATCH_D, w);
                    }
                    _ => unreachable!(),
                }
                push_res!(ra);
            }
            I32Rotl | I32Rotr | I64Rotl | I64Rotr => {
                let (b, _) = self.pop();
                let (a, _) = self.pop();
                let rb = self.loc_to_reg(b, B::SCRATCH_C);
                let ra = self.loc_to_reg(a, B::INT_STAGE);
                if matches!(op, I32Rotl | I64Rotl) {
                    self.be.neg(rb, rb, w); // rotl(x,n) = ror(x,-n)
                }
                self.be.shift_var(ShiftKind::Ror, ra, ra, rb, w);
                push_res!(ra);
            }
            I32Shl | I32ShrS | I32ShrU | I64Shl | I64ShrS | I64ShrU => {
                let (b, _) = self.pop();
                let (a, _) = self.pop();
                let rb = self.loc_to_reg(b, B::SCRATCH_C);
                let ra = self.loc_to_reg(a, B::INT_STAGE);
                let kind = match op {
                    I32Shl | I64Shl => ShiftKind::Lsl,
                    I32ShrS | I64ShrS => ShiftKind::Asr,
                    _ => ShiftKind::Lsr,
                };
                self.be.shift_var(kind, ra, ra, rb, w);
                push_res!(ra);
            }
            I32Eq | I32Ne | I32LtS | I32LtU | I32GtS | I32GtU | I32LeS | I32LeU | I32GeS
            | I32GeU | I64Eq | I64Ne | I64LtS | I64LtU | I64GtS | I64GtU | I64LeS | I64LeU
            | I64GeS | I64GeU => {
                let (b, _) = self.pop();
                let (a, _) = self.pop();
                let rb = self.loc_to_reg(b, B::SCRATCH_C);
                let ra = self.loc_to_reg(a, B::INT_STAGE);
                self.be.cmp(ra, rb, w);
                let cc = match op {
                    I32Eq | I64Eq => Cond::Eq,
                    I32Ne | I64Ne => Cond::Ne,
                    I32LtS | I64LtS => Cond::Lt,
                    I32LtU | I64LtU => Cond::Lo,
                    I32GtS | I64GtS => Cond::Gt,
                    I32GtU | I64GtU => Cond::Hi,
                    I32LeS | I64LeS => Cond::Le,
                    I32LeU | I64LeU => Cond::Ls,
                    I32GeS | I64GeS => Cond::Ge,
                    I32GeU | I64GeU => Cond::Hs,
                    _ => unreachable!(),
                };
                self.be.cset(ra, cc, w);
                push_res!(ra);
            }
            _ => {
                // binary ALU: add/sub/mul/and/orr/eor
                let (b, _) = self.pop();
                let (a, _) = self.pop();
                let rb = self.loc_to_reg(b, B::SCRATCH_C);
                let ra = self.loc_to_reg(a, B::INT_STAGE);
                match op {
                    I32Add | I64Add => self.be.add(ra, ra, rb, w),
                    I32Sub | I64Sub => self.be.sub(ra, ra, rb, w),
                    I32Mul | I64Mul => self.be.mul(ra, ra, rb, w),
                    I32And | I64And => self.be.and(ra, ra, rb, w),
                    I32Or | I64Or => self.be.orr(ra, ra, rb, w),
                    I32Xor | I64Xor => self.be.eor(ra, ra, rb, w),
                    _ => unreachable!(),
                }
                push_res!(ra);
            }
        }
    }

    /// Fused const-immediate binop: `instr` at `pc` is the const (not yet
    /// pushed); compile `a OP imm` for the binop at `pc`, skipping the const
    /// push. Returns false when `op` has no immediate variant of this width.
    fn compile_num_imm(&mut self, pc: usize, op: NumOp, imm: u64, w: bool) -> bool {
        use NumOp::*;
        let op_w = num_op_is_w(op);
        let fusable = matches!(
            op,
            I32Eq
                | I32Ne
                | I32LtS
                | I32LtU
                | I32GtS
                | I32GtU
                | I32LeS
                | I32LeU
                | I32GeS
                | I32GeU
                | I64Eq
                | I64Ne
                | I64LtS
                | I64LtU
                | I64GtS
                | I64GtU
                | I64LeS
                | I64LeU
                | I64GeS
                | I64GeU
                | I32Add
                | I32Sub
                | I32And
                | I32Or
                | I32Xor
                | I64Add
                | I64Sub
                | I64And
                | I64Or
                | I64Xor
                | I32Shl
                | I32ShrS
                | I32ShrU
                | I64Shl
                | I64ShrS
                | I64ShrU
        );
        if !fusable || op_w != w {
            return false;
        }
        self.pc = pc;
        // the const sits at the top of the stack semantically but was never
        // pushed: pop only `a` (the value below the const)
        let (a, _) = self.pop();
        let ra = self.loc_to_reg(a, B::INT_STAGE);
        let cmp_op = matches!(
            op,
            I32Eq
                | I32Ne
                | I32LtS
                | I32LtU
                | I32GtS
                | I32GtU
                | I32LeS
                | I32LeU
                | I32GeS
                | I32GeU
                | I64Eq
                | I64Ne
                | I64LtS
                | I64LtU
                | I64GtS
                | I64GtU
                | I64LeS
                | I64LeU
                | I64GeS
                | I64GeU
        );
        if cmp_op {
            let cc = match op {
                I32Eq | I64Eq => Cond::Eq,
                I32Ne | I64Ne => Cond::Ne,
                I32LtS | I64LtS => Cond::Lt,
                I32LtU | I64LtU => Cond::Lo,
                I32GtS | I64GtS => Cond::Gt,
                I32GtU | I64GtU => Cond::Hi,
                I32LeS | I64LeS => Cond::Le,
                I32LeU | I64LeU => Cond::Ls,
                I32GeS | I64GeS => Cond::Ge,
                I32GeU | I64GeU => Cond::Hs,
                _ => unreachable!(),
            };
            self.be.cmp_imm(ra, imm, w);
            self.be.cset(ra, cc, w);
            let loc = self.alloc(Kind::Int);
            match loc {
                Loc::X(r2) => {
                    if ra != r2 {
                        self.be.mov(r2, ra);
                    }
                    self.int_win[B::int_win_idx(r2)] = self.depth as i32;
                    self.depth += 1;
                }
                _ => unreachable!("int window"),
            }
            return true;
        }
        match op {
            I32Add | I64Add => self.be.alu_imm(AluOp::Add, ra, ra, imm, w),
            I32Sub | I64Sub => self.be.alu_imm(AluOp::Sub, ra, ra, imm, w),
            I32And | I64And => self.be.alu_imm(AluOp::And, ra, ra, imm, w),
            I32Or | I64Or => self.be.alu_imm(AluOp::Or, ra, ra, imm, w),
            I32Xor | I64Xor => self.be.alu_imm(AluOp::Xor, ra, ra, imm, w),
            I32Shl | I64Shl => {
                let sh = (imm as u32) & if w { 31 } else { 63 };
                self.be.shift_imm(ShiftKind::Lsl, ra, ra, sh, w);
            }
            I32ShrS | I64ShrS => {
                let sh = (imm as u32) & if w { 31 } else { 63 };
                self.be.shift_imm(ShiftKind::Asr, ra, ra, sh, w);
            }
            I32ShrU | I64ShrU => {
                let sh = (imm as u32) & if w { 31 } else { 63 };
                self.be.shift_imm(ShiftKind::Lsr, ra, ra, sh, w);
            }
            _ => unreachable!(),
        }
        let loc = self.alloc(Kind::Int);
        match loc {
            Loc::X(r2) => {
                if ra != r2 {
                    self.be.mov(r2, ra);
                }
                self.int_win[B::int_win_idx(r2)] = self.depth as i32;
                self.depth += 1;
            }
            _ => unreachable!("int window"),
        }
        true
    }
}

/// One compiled function: code buffer + per-pc entry table + br_table side
/// data (kept alive for jh_br_table_static's entry pointer).
pub struct CompiledCode {
    entries: Vec<*const u8>,
    _bte: Vec<BrTableEntry>,
    /// `alloc_code` buffer; released on drop.
    code: (*mut u8, usize),
}

impl Drop for CompiledCode {
    fn drop(&mut self) {
        unsafe { free_code(self.code.0, self.code.1) };
    }
}

impl CompiledFunc for CompiledCode {
    fn entry(&self, pc: usize) -> *const u8 {
        self.entries[pc]
    }

    fn len_pcs(&self) -> usize {
        self.entries.len()
    }
}

/// Compile one function with backend `be` (a fresh emitter is used per call).
pub fn compile_func<B: JITBackend>(
    be: &B,
    m: &Module,
    f: &Func,
) -> Result<Box<dyn CompiledFunc>, Error> {
    let lay = analyze(m, f);
    // int-only functions never hold a float in the fp window at a block
    // boundary, so the prologue/epilogue can skip saving those regs
    let uses_fp = lay
        .types
        .iter()
        .flatten()
        .any(|t| matches!(t, ValType::F32 | ValType::F64));
    let n = f.code.len();
    // br_table side tables (stable pointers)
    let mut bte: Vec<BrTableEntry> = Vec::new();
    let mut br_tables: Vec<(usize, (usize, u32))> = Vec::new(); // pc -> (bte off, n)
    for (pc, instr) in f.code.iter().enumerate() {
        if let Instr::BrTable { .. } = instr {
            let infos = &lay.brt.iter().find(|(p, _)| *p == pc).unwrap().1;
            br_tables.push((pc, (bte.len(), infos.len() as u32)));
            for bi in infos {
                bte.push(BrTableEntry {
                    target: bi.target,
                    height: bi.height,
                    arity: bi.arity,
                });
            }
        }
    }
    let nlocals = (f.params.len() + f.locals.len()) as u32;
    let mut cx = Cx {
        m,
        f,
        lay: &lay,
        be: be.fresh(),
        nlocals,
        int_win: [-1; WINDOW],
        fp_win: [-1; WINDOW],
        depth: 0,
        pc: 0,
        bte: &bte,
        br_tables: &br_tables,
        trap_fixups: Vec::new(),
        end_fixups: Vec::new(),
        br_fixups: Vec::new(),
        body_start: 0,
        uses_fp,
        win_clean: false,
    };
    // block_off/body_off in word units; entries are byte addrs
    let mut block_off = alloc::vec![0usize; n];
    let mut body_off = alloc::vec![0usize; n];
    let mut pc = 0;
    while pc < n {
        if !lay.starts[pc] {
            pc += 1;
            continue;
        }
        block_off[pc] = cx.be.pc();
        let mut e = pc + 1;
        while e < n && !lay.starts[e] {
            e += 1;
        }
        compile_block(&mut cx, pc, e);
        body_off[pc] = cx.body_start;
        pc = e;
    }
    // patch native branch fixups now that every body offset is known
    for (fx, target) in &cx.br_fixups {
        cx.be.patch_fix(*fx, body_off[*target as usize]);
    }
    let code = cx.be.take_code();
    let size = code.len().max(16);
    let base = alloc_code(size)?;
    unsafe {
        core::ptr::copy_nonoverlapping(code.as_ptr(), base, code.len());
    }
    unsafe { seal_exec(base, size) }?;
    // per-pc runner entries (block prologue): nearest block start <= pc
    let mut entries: Vec<*const u8> = Vec::with_capacity(n);
    let mut last = 0usize;
    for pc in 0..n {
        if lay.starts[pc] {
            last = pc;
        }
        entries.push(unsafe { base.add(block_off[last] * 4) as *const u8 });
    }
    Ok(Box::new(CompiledCode {
        entries,
        _bte: bte,
        code: (base, size),
    }))
}

/// Compile one fused block covering [start, end); control instructions are
/// terminal. Emits prologue/epilogue and the trap path with fixups.
fn compile_block<B: JITBackend>(cx: &mut Cx<B>, start: usize, end: usize) {
    cx.be.prologue(cx.uses_fp);
    cx.refresh_frame_ptr();
    cx.reload(start); // runner-entry path only; native entries land past this
    cx.body_start = cx.be.pc();
    cx.trap_fixups.clear();
    cx.end_fixups.clear();
    if !cx.lay.reachable[start] {
        // dead code after br/return: trap block
        cx.be.mov(B::arg(0), B::VM);
        cx.be
            .call_helper(haddr!(jh_unreachable as unsafe extern "C" fn(*mut Vm)));
        let fx = cx.be.b_fix();
        cx.end_fixups.push(fx);
    } else {
        cx.pc = start;
        cx.emit_block_grow(start, end);
        cx.refresh_frame_ptr(); // the grow loop may have realloc'd the stack
        let mut pc = start;
        let mut terminal = false;
        while pc < end {
            let instr = cx.f.code[pc].clone();
            if crate::bytecode::is_control(&instr) {
                compile_control(cx, pc, &instr);
                terminal = true;
                break;
            }
            // fused const-immediate: a const immediately followed by a binop
            // in the same block compiles as one immediate op, skipping the
            // const push entirely
            if pc + 1 < end {
                if let Some((v, w)) = const_val(&instr) {
                    // const-fold: const; const; trapless binop -> one const
                    if pc + 2 < end {
                        if let Some((v2, w2)) = const_val(&cx.f.code[pc + 1]) {
                            if w2 == w {
                                if let Instr::Num(op) = cx.f.code[pc + 2] {
                                    if let Some((r, rw)) = fold_const_binop(op, v, v2, w) {
                                        if rw {
                                            cx.be.mov_imm_w(B::INT_STAGE, r as u32);
                                        } else {
                                            cx.be.mov_imm(B::INT_STAGE, r);
                                        }
                                        cx.push_val(
                                            Loc::X(B::INT_STAGE),
                                            if rw { ValType::I32 } else { ValType::I64 },
                                        );
                                        pc += 3;
                                        continue;
                                    }
                                }
                            }
                        }
                    }
                    if let Instr::Num(op) = cx.f.code[pc + 1] {
                        if cx.compile_num_imm(pc + 1, op, v, w) {
                            pc += 2;
                            continue;
                        }
                    }
                    // left-const: const; single-int-push; commutative binop —
                    // for commutative ops `c OP x` == `x OP c`, so compile
                    // the push (without the const), then fuse the const as
                    // the immediate
                    if pc + 2 < end {
                        let mid = cx.f.code[pc + 1].clone();
                        if single_int_push(cx, &mid) {
                            if let Instr::Num(op) = cx.f.code[pc + 2] {
                                if comm_imm_binop(op) && num_op_is_w(op) == w {
                                    match &mid {
                                        Instr::LocalGet(i) => cx.compile_local_get(*i),
                                        Instr::GlobalGet(i) => cx.compile_global_get(*i),
                                        _ => unreachable!("single_int_push"),
                                    }
                                    let fused = cx.compile_num_imm(pc + 2, op, v, w);
                                    debug_assert!(fused);
                                    pc += 3;
                                    continue;
                                }
                            }
                        }
                    }
                }
            }
            cx.compile_op(pc, &instr);
            pc += 1;
        }
        if !terminal {
            if end < cx.lay.starts.len() {
                // native fallthrough to the next block's body (no runner
                // round-trip); `end` is a block start
                cx.native_br_window(end);
                let fx = cx.be.b_fix();
                cx.br_fixups.push((fx, end as u32));
            } else {
                // fallthrough past the function body: return via the runner
                cx.flush_len();
                cx.store_pc(end);
                let fx = cx.be.b_fix();
                cx.end_fixups.push(fx);
            }
        }
    }
    // trap path
    let trap_at = cx.be.pc();
    for fx in &cx.trap_fixups {
        cx.be.patch_fix(*fx, trap_at);
    }
    cx.be.mov(B::arg(1), B::RET0);
    cx.be.mov(B::arg(0), B::VM);
    cx.be
        .call_helper(haddr!(jh_trap as unsafe extern "C" fn(*mut Vm, u64)));
    // epilogue
    let epi_at = cx.be.pc();
    for fx in &cx.end_fixups {
        cx.be.patch_fix(*fx, epi_at);
    }
    cx.be.epilogue(cx.uses_fp);
}

/// Compile a terminal control instruction.
fn compile_control<B: JITBackend>(cx: &mut Cx<B>, pc: usize, instr: &Instr) {
    cx.pc = pc;
    match instr {
        Instr::Unreachable => {
            cx.be.mov(B::arg(0), B::VM);
            cx.be
                .call_helper(haddr!(jh_unreachable as unsafe extern "C" fn(*mut Vm)));
        }
        // Block/Loop/If/End/Jmp are native: ctrl is never read on the JIT path
        Instr::Block { .. } | Instr::Loop { .. } => {
            if pc + 1 < cx.lay.starts.len() {
                cx.native_br_window(pc + 1);
                let fx = cx.be.b_fix();
                cx.br_fixups.push((fx, (pc + 1) as u32));
            } else {
                cx.flush_len();
                cx.store_pc(pc + 1);
                let fx = cx.be.b_fix();
                cx.end_fixups.push(fx);
            }
        }
        Instr::If { else_pc, .. } => {
            let saved_int = cx.int_win;
            let saved_fp = cx.fp_win;
            let saved_clean = cx.win_clean;
            let saved_depth = cx.depth;
            let (loc, _) = cx.pop();
            let rc = cx.loc_to_reg(loc, B::MEM_ADDR);
            if rc != B::MEM_ADDR {
                cx.be.mov_w(B::MEM_ADDR, rc);
            }
            let els = cx.be.cb_fix(B::MEM_ADDR, false, true); // cond==0 -> else
                                                              // then (cond!=0): native branch to pc+1
            cx.native_br_window(pc + 1);
            let f1 = cx.be.b_fix();
            cx.br_fixups.push((f1, (pc + 1) as u32));
            let else_at = cx.be.pc();
            cx.be.patch_fix(els, else_at);
            // else: restore the pre-branch window, native branch to else_pc
            cx.int_win = saved_int;
            cx.fp_win = saved_fp;
            cx.win_clean = saved_clean;
            cx.depth = saved_depth;
            cx.native_br_window(*else_pc as usize);
            let f2 = cx.be.b_fix();
            cx.br_fixups.push((f2, *else_pc));
        }
        Instr::Jmp { target } => {
            cx.native_br_window(*target as usize);
            let fx = cx.be.b_fix();
            cx.br_fixups.push((fx, *target));
        }
        Instr::End => {
            if pc + 1 < cx.lay.starts.len() {
                cx.native_br_window(pc + 1);
                let fx = cx.be.b_fix();
                cx.br_fixups.push((fx, (pc + 1) as u32));
            } else {
                // function-level End: return via the runner
                cx.flush_len();
                cx.store_pc(pc + 1);
                let fx = cx.be.b_fix();
                cx.end_fixups.push(fx);
            }
        }
        Instr::Br { .. } => {
            if let Some(bi) = cx.lay.br[pc] {
                if bi.arity == 0 {
                    // no label values: pure native branch — no helper call,
                    // no stack.len write (lazy len recomputes it at the next
                    // flush_len)
                    cx.native_br_window(bi.target as usize);
                    let fx = cx.be.b_fix();
                    cx.br_fixups.push((fx, bi.target));
                } else {
                    // native: stack fixup via cold helper, then direct b to target body
                    cx.flush_len();
                    cx.be.mov_imm(B::arg(1), (cx.nlocals + bi.height) as u64);
                    cx.be.add(B::arg(1), B::FRAME_BASE, B::arg(1), false); // abs height
                    cx.be.mov_imm_w(B::arg(2), bi.arity);
                    cx.be.mov(B::arg(0), B::VM);
                    cx.be.call_helper(haddr!(
                        jh_br_stack as unsafe extern "C" fn(*mut Vm, u64, u32)
                    ));
                    cx.refresh_frame_ptr(); // move_top may have grown the stack
                    cx.reload(bi.target as usize);
                    let fx = cx.be.b_fix();
                    cx.br_fixups.push((fx, bi.target));
                }
            } else {
                // func-level label = return
                cx.flush_len();
                cx.be.mov(B::arg(0), B::VM);
                cx.be
                    .call_helper(haddr!(jh_ret as unsafe extern "C" fn(*mut Vm)));
            }
        }
        Instr::BrIf { .. } => {
            let bi = cx.lay.br[pc];
            let (loc, _) = cx.pop();
            let rc = cx.loc_to_reg(loc, B::MEM_ADDR);
            if rc != B::MEM_ADDR {
                cx.be.mov_w(B::MEM_ADDR, rc);
            }
            if let Some(bi) = bi {
                // cond==0 falls through to pc+1; cond!=0 takes the native branch.
                let saved_int = cx.int_win;
                let saved_fp = cx.fp_win;
                let saved_clean = cx.win_clean;
                let saved_depth = cx.depth;
                let fall = cx.be.cb_fix(B::MEM_ADDR, false, true);
                if bi.arity == 0 {
                    cx.native_br_window(bi.target as usize);
                } else {
                    cx.flush_len();
                    cx.be.mov_imm(B::arg(1), (cx.nlocals + bi.height) as u64);
                    cx.be.add(B::arg(1), B::FRAME_BASE, B::arg(1), false);
                    cx.be.mov_imm_w(B::arg(2), bi.arity);
                    cx.be.mov(B::arg(0), B::VM);
                    cx.be.call_helper(haddr!(
                        jh_br_stack as unsafe extern "C" fn(*mut Vm, u64, u32)
                    ));
                    cx.refresh_frame_ptr();
                    cx.reload(bi.target as usize);
                }
                let fx = cx.be.b_fix();
                cx.br_fixups.push((fx, bi.target));
                let fall_at = cx.be.pc();
                cx.be.patch_fix(fall, fall_at);
                cx.int_win = saved_int;
                cx.fp_win = saved_fp;
                cx.win_clean = saved_clean;
                cx.depth = saved_depth;
                cx.native_br_window(pc + 1);
                let fx2 = cx.be.b_fix();
                cx.br_fixups.push((fx2, (pc + 1) as u32));
            } else {
                let fall = cx.be.cb_fix(B::MEM_ADDR, false, true);
                let saved_int = cx.int_win;
                let saved_fp = cx.fp_win;
                let saved_clean = cx.win_clean;
                let saved_depth = cx.depth;
                cx.flush_len();
                cx.be.mov(B::arg(0), B::VM);
                cx.be
                    .call_helper(haddr!(jh_ret as unsafe extern "C" fn(*mut Vm)));
                let taken_end = cx.be.b_fix();
                cx.end_fixups.push(taken_end);
                let fall_at = cx.be.pc();
                cx.be.patch_fix(fall, fall_at);
                cx.int_win = saved_int;
                cx.fp_win = saved_fp;
                cx.win_clean = saved_clean;
                cx.depth = saved_depth;
                cx.flush_len();
                cx.store_pc(pc + 1);
                let fall_end = cx.be.b_fix();
                cx.end_fixups.push(fall_end);
            }
        }
        Instr::BrTable { .. } => {
            // static per-target dispatch (no ctrl read); sets frame.pc, exits to runner
            cx.flush_len();
            let (off, n) = cx
                .br_tables
                .iter()
                .find(|(p, _)| *p == pc)
                .map(|(_, v)| *v)
                .expect("br_table side entry");
            let ptr = cx.bte.as_ptr() as usize + off * core::mem::size_of::<BrTableEntry>();
            cx.be.mov(B::arg(0), B::VM);
            cx.be.mov_imm(B::arg(1), ptr as u64);
            cx.be.mov_imm_w(B::arg(2), n);
            cx.be.call_helper(haddr!(
                jh_br_table_static as unsafe extern "C" fn(*mut Vm, *const BrTableEntry, u32)
            ));
        }
        Instr::Return => {
            cx.flush_len();
            cx.be.mov(B::arg(0), B::VM);
            cx.be
                .call_helper(haddr!(jh_ret as unsafe extern "C" fn(*mut Vm)));
        }
        Instr::Call { func } => {
            cx.flush_len();
            cx.be.mov(B::arg(0), B::VM);
            cx.be.mov_imm_w(B::arg(1), pc as u32);
            cx.be.mov_imm_w(B::arg(2), *func);
            cx.be.call_helper(haddr!(
                jh_call as unsafe extern "C" fn(*mut Vm, u32, u32) -> u64
            ));
            cx.trap_check();
        }
        Instr::CallIndirect { typeidx, table } => {
            cx.flush_len();
            cx.be.mov(B::arg(0), B::VM);
            cx.be.mov_imm_w(B::arg(1), pc as u32);
            cx.be.mov_imm_w(B::arg(2), *typeidx);
            cx.be.mov_imm_w(B::arg(3), *table);
            cx.be.call_helper(haddr!(
                jh_call_indirect as unsafe extern "C" fn(*mut Vm, u32, u32, u32) -> u64
            ));
            cx.trap_check();
        }
        _ => unreachable!("not a control instr"),
    }
    let fx = cx.be.b_fix();
    cx.end_fixups.push(fx);
}

/// Run `inst.funcs[func]` under the JIT: same frame protocol as the
/// interpreter, but each instruction executes as a machine-code block.
pub fn run(
    _store: &Store,
    inst: &Rc<Instance>,
    func: u32,
    args: &[Val],
) -> Result<Vec<Val>, Error> {
    let mut vm = Vm::new();
    vm.stack_mut().extend_from_slice(args);
    vm.push_call(inst.clone(), func)?;
    loop {
        // the current block leaves the next pc in frame.pc
        let (pc, jit) = {
            let f = vm
                .frames_mut()
                .last_mut()
                .ok_or(Error::Host("jit: no frame".into()))?;
            let pc = f.pc;
            let jit = match &f.inst.funcs[f.funcidx as usize] {
                crate::interp::FuncInst::WASM { jit: Some(j), .. } => j.clone(),
                _ => return Err(Error::Host("jit: function not compiled".into())),
            };
            (pc, jit)
        };
        if pc >= jit.len_pcs() {
            vm.ret_pub();
            if vm.frames_mut().is_empty() {
                break;
            }
            continue;
        }
        let entry = jit.entry(pc);
        let block: extern "C" fn(*mut Vm) = unsafe { core::mem::transmute(entry) };
        block(&mut vm as *mut Vm);
        if let Some(trap) = vm.take_trap() {
            return Err(Error::Trap(trap));
        }
        if let Some(code) = vm.take_exit() {
            return Err(Error::Exit(code));
        }
        if vm.frames_mut().is_empty() {
            break;
        }
    }
    Ok(vm.stack_mut().take())
}

// jh_* helpers: cold paths only (calls, traps, table/bulk, not-yet-native ops);
// the block flushes its window to the stack before calling these

/// # Safety
/// JIT-generated code only
#[no_mangle]
pub unsafe extern "C" fn jh_br_stack(vm: *mut Vm, height: u64, arity: u32) {
    let vm = unsafe { &mut *vm };
    vm.stack_mut().move_top(height as usize, arity as usize);
}

/// br_table side-table entry (repr(C), one per target, default last).
#[repr(C)]
pub struct BrTableEntry {
    pub target: u32,
    pub height: u32, // operand-relative label height
    pub arity: u32,
}

/// br_table dispatch with static per-target info (no ctrl read): pop index,
/// # Safety
/// JIT-generated code only
#[no_mangle]
pub unsafe extern "C" fn jh_br_table_static(vm: *mut Vm, tbl: *const BrTableEntry, n: u32) {
    let vm = unsafe { &mut *vm };
    let i = match vm.stack_mut().pop() {
        Some(Val::I32(v)) => v as u32 as usize,
        _ => unreachable!("validated"),
    };
    let e = unsafe { &*tbl.add(if i < n as usize { i } else { n as usize - 1 }) };
    if e.target == u32::MAX {
        // func-level target = return
        vm.ret_pub();
        return;
    }
    let abs = {
        let f = vm.frames_mut().last().unwrap();
        let nlocals = f.code.params.len() + f.code.locals.len();
        f.base + nlocals + e.height as usize
    };
    vm.stack_mut().move_top(abs, e.arity as usize);
    vm.frames_mut().last_mut().unwrap().pc = e.target as usize;
}

/// Call: set the caller's pc to pc+1, then push the callee frame. Returns 0
/// on success, or a trap ordinal+1 to unwind with.
/// # Safety
/// JIT-generated code only
#[no_mangle]
pub unsafe extern "C" fn jh_call(vm: *mut Vm, pc: u32, func: u32) -> u64 {
    let vm = unsafe { &mut *vm };
    let inst = vm.frames_mut().last().unwrap().inst.clone();
    vm.frames_mut().last_mut().unwrap().pc = pc as usize + 1;
    match vm.call_pub(inst, func) {
        Ok(()) => 0,
        Err(Error::Exit(code)) => {
            vm.set_exit(code);
            0
        }
        Err(Error::Trap(t)) => trap_ordinal(t) as u64 + 1,
        Err(_) => 1,
    }
}

/// call_indirect: set caller pc, pop the table index, type-check, call.
/// # Safety
/// JIT-generated code only
#[no_mangle]
pub unsafe extern "C" fn jh_call_indirect(vm: *mut Vm, pc: u32, typeidx: u32, table: u32) -> u64 {
    let vm = unsafe { &mut *vm };
    let inst = vm.frames_mut().last().unwrap().inst.clone();
    vm.frames_mut().last_mut().unwrap().pc = pc as usize + 1;
    let r = (|| -> Result<(), Trap> {
        let i = match vm.stack_mut().pop() {
            Some(Val::I32(v)) => v as u32 as usize,
            _ => unreachable!(),
        };
        // shared with the interpreter: resolves the entry's owning instance
        // for imported (shared) tables
        let (owner, func) = crate::interp::call_indirect_target(&inst, table, typeidx, i)?;
        match vm.call_pub(owner, func) {
            Ok(()) => Ok(()),
            Err(Error::Exit(code)) => {
                vm.set_exit(code);
                Ok(())
            }
            Err(Error::Trap(t)) => Err(t),
            Err(_) => Err(Trap::Unreachable),
        }
    })();
    match r {
        Ok(()) => 0,
        Err(t) => trap_ordinal(t) as u64 + 1,
    }
}

/// # Safety
/// JIT-generated code only
#[no_mangle]
pub unsafe extern "C" fn jh_stack_grow(vm: *mut Vm) {
    unsafe { &mut *vm }.grow_stack_pub();
}

/// # Safety
/// JIT-generated code only
#[no_mangle]
pub unsafe extern "C" fn jh_trap(vm: *mut Vm, ordinal: u64) {
    if ordinal > 0 {
        unsafe { &mut *vm }.set_trap(trap_from_ordinal((ordinal - 1) as u8));
    }
}

/// # Safety
/// JIT-generated code only
#[no_mangle]
pub unsafe extern "C" fn jh_ret(vm: *mut Vm) {
    unsafe { &mut *vm }.ret_pub();
}

/// # Safety
/// JIT-generated code only
#[no_mangle]
pub unsafe extern "C" fn jh_unreachable(vm: *mut Vm) {
    unsafe { &mut *vm }.set_trap(Trap::Unreachable);
}

/// Interp fallback for one JIT instr; returns trap ordinal+1 on trap.
/// # Safety
/// JIT-generated code only
#[no_mangle]
pub unsafe extern "C" fn jh_exec_slow(vm: *mut Vm, pc: u32) -> u64 {
    let vm = unsafe { &mut *vm };
    let r = (|| -> Result<(), Error> {
        let f = vm
            .frames_mut()
            .last()
            .ok_or(Error::Host("no frame".into()))?;
        let inst = f.inst.clone();
        let instr = f.code.code[pc as usize].clone();
        vm.exec_pub(&inst, instr)
    })();
    match r {
        Ok(()) => 0,
        Err(Error::Trap(t)) => trap_ordinal(t) as u64 + 1,
        Err(_) => 1,
    }
}

const TRAP_ORDINALS: &[Trap] = &[
    Trap::Unreachable,
    Trap::OutOfBoundsMemory,
    Trap::OutOfBoundsTable,
    Trap::IndirectCallTypeMismatch,
    Trap::UndefinedElement,
    Trap::UninitializedElement,
    Trap::InvalidConversionToInteger,
    Trap::IntegerOverflow,
    Trap::IntegerDivideByZero,
    Trap::CallStackExhausted,
    // appended last so existing ordinals stay stable; OutOfFuel is not
    // produced yet (no fuel metering), but trap_ordinal must stay total
    Trap::OutOfFuel,
];

pub(crate) fn trap_ordinal(t: Trap) -> u8 {
    TRAP_ORDINALS.iter().position(|x| *x == t).unwrap() as u8
}

fn trap_from_ordinal(o: u8) -> Trap {
    TRAP_ORDINALS[o as usize]
}

#[cfg(feature = "std")]
extern "C" {
    fn mmap(addr: *mut u8, len: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut u8;
    fn mprotect(addr: *mut u8, len: usize, prot: i32) -> i32;
    fn munmap(addr: *mut u8, len: usize) -> i32;
    #[cfg(target_os = "macos")]
    fn pthread_jit_write_protect_np(enabled: i32);
}

#[cfg(feature = "std")]
const PROT_READ: i32 = 1;
#[cfg(feature = "std")]
const PROT_WRITE: i32 = 2;
#[cfg(feature = "std")]
const PROT_EXEC: i32 = 4;
#[cfg(feature = "std")]
const MAP_PRIVATE: i32 = 0x02;
#[cfg(all(feature = "std", target_os = "macos"))]
const MAP_ANONYMOUS: i32 = 0x1000;
#[cfg(all(feature = "std", target_os = "macos"))]
const MAP_JIT: i32 = 0x0800;
#[cfg(all(feature = "std", not(target_os = "macos")))]
const MAP_ANONYMOUS: i32 = 0x20; // linux
#[cfg(all(feature = "std", not(target_os = "macos")))]
const MAP_JIT: i32 = 0;

#[cfg(all(feature = "std", target_os = "macos"))]
fn jit_write_protect(on: bool) {
    unsafe { pthread_jit_write_protect_np(on as i32) }
}
#[cfg(all(feature = "std", not(target_os = "macos")))]
fn jit_write_protect(_on: bool) {}

/// Allocate `size` bytes of executable memory (RW until [`seal_exec`]).
pub fn alloc_code(size: usize) -> Result<*mut u8, Error> {
    #[cfg(feature = "std")]
    {
        jit_write_protect(false);
        let p = unsafe {
            mmap(
                core::ptr::null_mut(),
                size,
                PROT_READ | PROT_WRITE,
                MAP_PRIVATE | MAP_ANONYMOUS | MAP_JIT,
                -1,
                0,
            )
        };
        if p as isize == -1 {
            return Err(Error::Host("mmap failed".into()));
        }
        Ok(p)
    }
    #[cfg(all(not(feature = "std"), feature = "kernel"))]
    {
        match crate::kernel::current_ops() {
            Some(ops) => Ok((ops.code_alloc)(size)),
            None => Err(Error::Host("alloc_code: no ctx ops".into())),
        }
    }
    #[cfg(not(any(feature = "std", feature = "kernel")))]
    {
        let _ = size;
        Err(Error::Host(
            "alloc_code needs the std host or a kernel embedder".into(),
        ))
    }
}

/// Release a code buffer from [`alloc_code`] (the mirror of the embedder's
/// `code_free` / `munmap`).
///
/// # Safety
/// `base`/`size` must come from [`alloc_code`] and not be used afterwards.
pub unsafe fn free_code(base: *mut u8, size: usize) {
    #[cfg(feature = "std")]
    unsafe {
        munmap(base, size);
    }
    #[cfg(all(not(feature = "std"), feature = "kernel"))]
    unsafe {
        if let Some(ops) = crate::kernel::current_ops() {
            (ops.code_free)(base, size);
        }
    }
    #[cfg(not(any(feature = "std", feature = "kernel")))]
    {
        let _ = (base, size);
    }
}

/// Flip a code buffer from RW to RX.
///
/// # Safety
/// `base`/`size` must describe a live code buffer from `alloc_code`.
pub unsafe fn seal_exec(base: *mut u8, size: usize) -> Result<(), Error> {
    #[cfg(feature = "std")]
    {
        // HACK: NO_WP keeps macOS JIT write-protect off (debugging only)
        if std::env::var_os("NO_WP").is_none() {
            jit_write_protect(true);
        }
        if unsafe { mprotect(base, size, PROT_READ | PROT_EXEC) } != 0 {
            return Err(Error::Host("mprotect failed".into()));
        }
        Ok(())
    }
    #[cfg(all(not(feature = "std"), feature = "kernel"))]
    {
        if let Some(ops) = crate::kernel::current_ops() {
            (ops.code_protect)(base, size);
        }
        Ok(())
    }
    #[cfg(not(any(feature = "std", feature = "kernel")))]
    {
        let _ = (base, size);
        Ok(())
    }
}

/// Compile all defined functions of a module with the JIT (called from
/// Store::instantiate when the JIT backend is selected).
pub fn compile_module(_store: &Store, _inst: &mut Instance) -> Result<(), Error> {
    #[cfg(not(any(target_arch = "aarch64", target_arch = "riscv64")))]
    return Err(Error::Host("no JIT backend for this arch".into()));
    #[cfg(target_arch = "aarch64")]
    {
        compile_module_with(crate::arch::arm64::Arm64JIT::new()?, _inst)
    }
    #[cfg(target_arch = "riscv64")]
    {
        compile_module_with(crate::arch::rv64::Rv64JIT::new()?, _inst)
    }
}

fn compile_module_with<B: JITBackend>(be: B, inst: &mut Instance) -> Result<(), Error> {
    let module = inst.module.clone();
    let n_imp = module.import_counts().0 as usize;
    for (i, _) in module.funcs.iter().enumerate() {
        let f = crate::bytecode::compile_func(&module, n_imp as u32 + i as u32)?;
        let compiled = compile_func(&be, &module, &f)?;
        if let crate::interp::FuncInst::WASM { jit, .. } = &mut inst.funcs[n_imp + i] {
            *jit = Some(Rc::from(compiled));
        }
    }
    Ok(())
}
