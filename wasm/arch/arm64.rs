//! arm64 JIT backend: fused basic blocks with a register window over the
//! operand stack. Encodings are named-enum helpers, never raw hex (verified vs
//! llvm-mc; C-engine pitfalls apply: STP/LDP imm7 scaled, ADD imm12 unscaled
//! vs LDR/STR imm12 scaled, cond at bits 3:0 of b.cond).
//! Block ABI `extern "C" fn(vm)`; next pc left in `frame.pc`. Registers
//! (callee-saved, survive helper calls): x19=vm, x28=frame.base, x20-x27 int
//! window, d8-d15 FP window; x0-x8 helper args, x9/x14 scratch, x10 int staging,
//! d0 FP staging, x16 helper target. All intra-function control flow (block/
//! loop/if/end/jmp/br/br_if/br_table and block fallthrough) is native direct `b`
//! to the target block's body (offsets known after emission via fixups), so one
//! call into a function runs its whole body; the operand-stack fixup at branches
//! is the cold jh_br_stack helper. jh_* helpers remain only for real exits:
//! calls, return/func-level br, traps, stack grow, table/bulk, not-yet-native ops.

use alloc::boxed::Box;
use alloc::vec::Vec;

use crate::binary::{Module, ValType};
use crate::bytecode::{analyze, Func, FuncLayout, Instr, Kind, NumOp};
use crate::interp::layout as L;
use crate::jit::{self, CompiledFunc, JITBackend};
use crate::Error;

// Registers + condition codes (named, no raw numbers)

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Reg {
    X0, X1, X2, X3, X4, X5, X6, X7, X8, X9, X10, X11, X12, X13, X14, X15, X16, X17,
    X19, X20, X21, X22, X23, X24, X25, X26, X27, X28, X29, X30, SP, ZR,
    D0, D1, D2, D3, D4, D5, D6, D7, D8, D9, D10, D11, D12, D13, D14, D15,
}

impl Reg {
    fn x(self) -> u32 {
        match self {
            Reg::X0 => 0, Reg::X1 => 1, Reg::X2 => 2, Reg::X3 => 3, Reg::X4 => 4,
            Reg::X5 => 5, Reg::X6 => 6, Reg::X7 => 7, Reg::X8 => 8, Reg::X9 => 9,
            Reg::X10 => 10, Reg::X11 => 11, Reg::X12 => 12, Reg::X13 => 13, Reg::X14 => 14,
            Reg::X15 => 15, Reg::X16 => 16, Reg::X17 => 17, Reg::X19 => 19, Reg::X20 => 20,
            Reg::X21 => 21, Reg::X22 => 22, Reg::X23 => 23, Reg::X24 => 24, Reg::X25 => 25,
            Reg::X26 => 26, Reg::X27 => 27, Reg::X28 => 28, Reg::X29 => 29, Reg::X30 => 30, Reg::SP => 31,
            Reg::ZR => 31,
            Reg::D0 => 0, Reg::D1 => 1, Reg::D2 => 2, Reg::D3 => 3, Reg::D4 => 4,
            Reg::D5 => 5, Reg::D6 => 6, Reg::D7 => 7, Reg::D8 => 8, Reg::D9 => 9,
            Reg::D10 => 10, Reg::D11 => 11, Reg::D12 => 12, Reg::D13 => 13,
            Reg::D14 => 14, Reg::D15 => 15,
        }
    }
    fn w(self) -> u32 {
        self.x()
    }
    fn d(self) -> u32 {
        self.x()
    }
    /// the int-window register x20+i for window slot i
    fn win_x(i: usize) -> Reg {
        [Reg::X20, Reg::X21, Reg::X22, Reg::X23, Reg::X24, Reg::X25, Reg::X26, Reg::X27][i]
    }
    /// the fp-window register d8+i for window slot i
    fn win_d(i: usize) -> Reg {
        [Reg::D8, Reg::D9, Reg::D10, Reg::D11, Reg::D12, Reg::D13, Reg::D14, Reg::D15][i]
    }
}

/// Condition codes (the cond field lives at bits 3:0 of b.cond).
#[derive(Clone, Copy)]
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


/// log2 of the 16-byte stack slot (Val) size: slot index -> byte offset.
const VAL_SIZE_SHIFT: u32 = 4;
/// wasm memory page is 64 KiB: memory.size = mem_len >> WASM_PAGE_SHIFT.
const WASM_PAGE_SHIFT: u32 = 16;
/// number of int / FP registers in the operand window.
const WINDOW: usize = 8;
/// first window register numbers (x20.. / d8..): window slot i -> reg base+i.
const WIN_X_BASE: u32 = 20;
const WIN_D_BASE: u32 = 8;

/// named special registers (callee-saved roles survive helper calls per ABI).
const VM: Reg = Reg::X19; // the Vm pointer, pinned for the whole block
const FRAME_BASE: Reg = Reg::X28; // current frame's base slot index
const ARG0: Reg = Reg::X0;
const ARG1: Reg = Reg::X1;
const ARG2: Reg = Reg::X2;
const ARG3: Reg = Reg::X3;
const ARG4: Reg = Reg::X4;
const ARG5: Reg = Reg::X5;
const RET0: Reg = Reg::X0; // x0 is also the return value
const SCRATCH_A: Reg = Reg::X9; // address computation
const INT_STAGE: Reg = Reg::X10; // int result staging
const MEM_ADDR: Reg = Reg::X12; // memory base operand
const EA: Reg = Reg::X13; // effective address
const SCRATCH_B: Reg = Reg::X14; // immediate / scratch
const HELPER: Reg = Reg::X16; // helper call target
const FP_STAGE: Reg = Reg::D0; // FP result staging

pub struct Enc {
    pub buf: Vec<u8>,
}

impl Enc {
    fn word(&mut self, w: u32) {
        self.buf.extend_from_slice(&w.to_le_bytes());
    }

    /// word index of the next instruction (for fixup patching)
    fn pc(&self) -> usize {
        self.buf.len() / 4
    }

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
        self.word(0x7280_0000 | (hw << 21) | (((imm >> shift) & 0xFFFF) as u32) << 5 | rd.w());
    }

    /// mov xd, xm (orr xd, xzr, xm)
    fn mov(&mut self, rd: Reg, rm: Reg) {
        self.word(0xAA00_03E0 | (rm.x() << 16) | rd.x());
    }

    /// mov wd, wm (32-bit mov, zero-extends into xd)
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

    /// add rd, rn, rm, lsl #amount
    fn add_shifted(&mut self, rd: Reg, rn: Reg, rm: Reg, amount: u32, w: bool) {
        let base = if w { 0x0B00_0000 } else { 0x8B00_0000 };
        self.word(base | (amount << 10) | (rm.x() << 16) | (rn.x() << 5) | rd.x());
    }

    /// add/sub immediate (imm12, no shift)
    fn add_imm(&mut self, rd: Reg, rn: Reg, imm: u32, w: bool) {
        let base = if w { 0x1100_0000 } else { 0x9100_0000 };
        self.word(base | ((imm & 0xFFF) << 10) | (rn.x() << 5) | rd.x());
    }

    fn sub_imm(&mut self, rd: Reg, rn: Reg, imm: u32, w: bool) {
        let base = if w { 0x5100_0000 } else { 0xD100_0000 };
        self.word(base | ((imm & 0xFFF) << 10) | (rn.x() << 5) | rd.x());
    }

    /// neg rd, rm (sub rd, zr, rm)
    fn neg(&mut self, rd: Reg, rm: Reg, w: bool) {
        self.sub(rd, Reg::ZR, rm, w);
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

    /// lsr rd, rn, #imm (UBFM)
    fn lsr_imm(&mut self, rd: Reg, rn: Reg, imm: u32, w: bool) {
        let (base, imms) = if w { (0x5300_0000, 31) } else { (0xD340_0000, 63) }; // UBFM: N must equal sf
        self.word(base | (imm << 16) | (imms << 10) | (rn.x() << 5) | rd.x());
    }

    /// sxtb/sxth (w or x) and sxtw — SBFM aliases
    fn sxtb(&mut self, rd: Reg, rn: Reg, w: bool) {
        let base = if w { 0x1300_0000 } else { 0x9340_0000 };
        self.word(base | (7 << 10) | (rn.x() << 5) | rd.x());
    }
    fn sxth(&mut self, rd: Reg, rn: Reg, w: bool) {
        let base = if w { 0x1300_0000 } else { 0x9340_0000 };
        self.word(base | (15 << 10) | (rn.x() << 5) | rd.x());
    }
    fn sxtw(&mut self, rd: Reg, rn: Reg) {
        self.word(0x9340_0000 | (31 << 10) | (rn.x() << 5) | rd.x());
    }

    fn clz(&mut self, rd: Reg, rn: Reg, w: bool) {
        let base = if w { 0x5AC0_1000 } else { 0xDAC0_1000 };
        self.word(base | (rn.x() << 5) | rd.x());
    }

    /// rbit rd, rn (bit-reverse). Base ARMv8.0, so ctz is native as
    /// clz(rbit(x)) — the CSSC ctz encoding itself is ARMv8.1 only.
    fn rbit(&mut self, rd: Reg, rn: Reg, w: bool) {
        let base = if w { 0x5AC0_0000 } else { 0xDAC0_0000 };
        self.word(base | (rn.x() << 5) | rd.x());
    }

    fn sdiv(&mut self, rd: Reg, rn: Reg, rm: Reg, w: bool) {
        let base = if w { 0x1AC0_0C00 } else { 0x9AC0_0C00 };
        self.word(base | (rm.x() << 16) | (rn.x() << 5) | rd.x());
    }

    fn udiv(&mut self, rd: Reg, rn: Reg, rm: Reg, w: bool) {
        let base = if w { 0x1AC0_0800 } else { 0x9AC0_0800 };
        self.word(base | (rm.x() << 16) | (rn.x() << 5) | rd.x());
    }

    /// msub rd, rn, rm, ra  (rd = ra - rn*rm)
    fn msub(&mut self, rd: Reg, rn: Reg, rm: Reg, ra: Reg, w: bool) {
        let base = if w { 0x1B00_8000 } else { 0x9B00_8000 };
        self.word(base | (rm.x() << 16) | (ra.x() << 10) | (rn.x() << 5) | rd.x());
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

    /// csel rd, rn, rm, cc (rd = cc ? rn : rm)
    fn csel(&mut self, rd: Reg, rn: Reg, rm: Reg, cc: Cond, w: bool) {
        let base = if w { 0x1A80_0000 } else { 0x9A80_0000 };
        self.word(base | (rm.x() << 16) | (cc.bits() << 12) | (rn.x() << 5) | rd.x());
    }

    /// three-FP-reg op: fop Sd/Dd, Sn/Dn, Sm/Dm
    fn fp3(&mut self, base_s: u32, base_d: u32, rd: Reg, rn: Reg, rm: Reg, d: bool) {
        let base = if d { base_d } else { base_s };
        self.word(base | (rm.d() << 16) | (rn.d() << 5) | rd.d());
    }
    fn fadd(&mut self, rd: Reg, rn: Reg, rm: Reg, d: bool) { self.fp3(0x1E20_2800, 0x1E60_2800, rd, rn, rm, d) }
    fn fsub(&mut self, rd: Reg, rn: Reg, rm: Reg, d: bool) { self.fp3(0x1E20_3800, 0x1E60_3800, rd, rn, rm, d) }
    fn fmul(&mut self, rd: Reg, rn: Reg, rm: Reg, d: bool) { self.fp3(0x1E20_0800, 0x1E60_0800, rd, rn, rm, d) }
    fn fdiv(&mut self, rd: Reg, rn: Reg, rm: Reg, d: bool) { self.fp3(0x1E20_1800, 0x1E60_1800, rd, rn, rm, d) }
    fn fmin(&mut self, rd: Reg, rn: Reg, rm: Reg, d: bool) { self.fp3(0x1E20_5800, 0x1E60_5800, rd, rn, rm, d) }
    fn fmax(&mut self, rd: Reg, rn: Reg, rm: Reg, d: bool) { self.fp3(0x1E20_4800, 0x1E60_4800, rd, rn, rm, d) }

    /// two-FP-reg op: fop Sd/Dd, Sn/Dn
    fn fp2(&mut self, base_s: u32, base_d: u32, rd: Reg, rn: Reg, d: bool) {
        let base = if d { base_d } else { base_s };
        self.word(base | (rn.d() << 5) | rd.d());
    }
    fn fsqrt(&mut self, rd: Reg, rn: Reg, d: bool) { self.fp2(0x1E21_C000, 0x1E61_C000, rd, rn, d) }
    fn fabs(&mut self, rd: Reg, rn: Reg, d: bool) { self.fp2(0x1E20_C000, 0x1E60_C000, rd, rn, d) }
    fn fneg(&mut self, rd: Reg, rn: Reg, d: bool) { self.fp2(0x1E21_4000, 0x1E61_4000, rd, rn, d) }
    fn frintn(&mut self, rd: Reg, rn: Reg, d: bool) { self.fp2(0x1E24_4000, 0x1E64_4000, rd, rn, d) }
    fn frintp(&mut self, rd: Reg, rn: Reg, d: bool) { self.fp2(0x1E24_C000, 0x1E64_C000, rd, rn, d) }
    fn frintm(&mut self, rd: Reg, rn: Reg, d: bool) { self.fp2(0x1E25_4000, 0x1E65_4000, rd, rn, d) }
    fn frintz(&mut self, rd: Reg, rn: Reg, d: bool) { self.fp2(0x1E25_C000, 0x1E65_C000, rd, rn, d) }

    /// fcmp Sn/Dn, Sm/Dm (sets NZCV; unordered (NaN) => N=0 Z=0 C=1 V=1)
    fn fcmp(&mut self, rn: Reg, rm: Reg, d: bool) {
        let base = if d { 0x1E60_2000 } else { 0x1E20_2000 };
        self.word(base | (rm.d() << 16) | (rn.d() << 5));
    }

    /// fcsel Sd/Dd, Sn/Dn, Sm/Dm, cc (cc ? rn : rm)
    fn fcsel(&mut self, rd: Reg, rn: Reg, rm: Reg, cc: Cond, d: bool) {
        let base = if d { 0x1E60_0C00 } else { 0x1E20_0C00 };
        self.word(base | (rm.d() << 16) | (cc.bits() << 12) | (rn.d() << 5) | rd.d());
    }

    /// float->int: FCVTZS/ZU (caller trap-checks) or FCVTAS/AU (sat, NaN->0).
    /// src_d=64-bit float src, dst_x=64-bit int dst; bit22=float width,
    /// bit31=int width, 0x10000=unsigned, AS/AU instead of ZS/ZU when sat.
    fn fcvtfi(&mut self, rd: Reg, rn: Reg, src_d: bool, dst_x: bool, unsigned: bool, sat: bool) {
        let mut base = match (unsigned, sat) {
            (false, false) => 0x1E38_0000, // FCVTZS
            (true, false) => 0x1E39_0000,  // FCVTZU
            (false, true) => 0x1E24_0000,  // FCVTAS
            (true, true) => 0x1E25_0000,   // FCVTAU
        };
        if src_d {
            base |= 0x0040_0000;
        }
        if dst_x {
            base |= 0x8000_0000;
        }
        self.word(base | (rn.d() << 5) | rd.x());
    }

    /// int->float SCVTF/UCVTF. Base 0x1E22_0000/0x1E23_0000 + 0x400000 (f64 dst)
    /// + 0x80000000 (x src).
    fn scvtf(&mut self, rd: Reg, rn: Reg, src_x: bool, dst_d: bool, unsigned: bool) {
        let mut base = if unsigned { 0x1E23_0000 } else { 0x1E22_0000 };
        if dst_d {
            base |= 0x0040_0000;
        }
        if src_x {
            base |= 0x8000_0000;
        }
        self.word(base | (rn.x() << 5) | rd.d());
    }

    /// fcvt between float widths: promote = S->D, demote = D->S
    fn fcvt_pd(&mut self, rd: Reg, rn: Reg, promote: bool) {
        let base = if promote { 0x1E22_C000 } else { 0x1E62_4000 };
        self.word(base | (rn.d() << 5) | rd.d());
    }

    /// fmov Dd, Dn (64-bit FP register move)
    fn fmov_dd(&mut self, rd: Reg, rn: Reg) {
        self.word(0x1E60_4000 | (rn.d() << 5) | rd.d());
    }

    /// fmov between an FP and an int register. to_fp: int -> FP; d = 64-bit
    /// (Dd<->Xn), else 32-bit (Sd<->Wn)
    fn fmov_xf(&mut self, rd: Reg, rn: Reg, to_fp: bool, d: bool) {
        let base = match (to_fp, d) {
            (true, false) => 0x1E27_0000,  // fmov Sd, Wn
            (true, true) => 0x9E67_0000,   // fmov Dd, Xn
            (false, false) => 0x1E26_0000, // fmov Wn, Sn
            (false, true) => 0x9E66_0000,  // fmov Xn, Dn
        };
        self.word(base | (rn.x() << 5) | rd.x());
    }

    fn ldst(&mut self, base: u32, rt: Reg, rn: Reg, off: u32) {
        let scale = match base {
            0xF900_0000 | 0xF940_0000 | 0xFD00_0000 | 0xFD40_0000 => 8,
            0xB900_0000 | 0xB940_0000 | 0xB980_0000 | 0xBD00_0000 | 0xBD40_0000 => 4,
            0x7900_0000 | 0x7940_0000 | 0x7980_0000 | 0x79C0_0000 => 2,
            _ => 1,
        };
        assert!(off % scale == 0 && off / scale < 4096, "ldst offset out of range");
        self.word(base | ((off / scale) << 10) | (rn.x() << 5) | rt.x());
    }

    fn ldr_x(&mut self, rt: Reg, rn: Reg, off: u32) { self.ldst(0xF940_0000, rt, rn, off) }
    fn str_x(&mut self, rt: Reg, rn: Reg, off: u32) { self.ldst(0xF900_0000, rt, rn, off) }
    fn ldr_w(&mut self, rt: Reg, rn: Reg, off: u32) { self.ldst(0xB940_0000, rt, rn, off) }
    fn str_w(&mut self, rt: Reg, rn: Reg, off: u32) { self.ldst(0xB900_0000, rt, rn, off) }
    fn ldrb(&mut self, rt: Reg, rn: Reg, off: u32) { self.ldst(0x3940_0000, rt, rn, off) }
    fn strb(&mut self, rt: Reg, rn: Reg, off: u32) { self.ldst(0x3900_0000, rt, rn, off) }
    fn ldrh(&mut self, rt: Reg, rn: Reg, off: u32) { self.ldst(0x7940_0000, rt, rn, off) }
    fn strh(&mut self, rt: Reg, rn: Reg, off: u32) { self.ldst(0x7900_0000, rt, rn, off) }
    fn ldrsb_w(&mut self, rt: Reg, rn: Reg, off: u32) { self.ldst(0x39C0_0000, rt, rn, off) }
    fn ldrsb_x(&mut self, rt: Reg, rn: Reg, off: u32) { self.ldst(0x3980_0000, rt, rn, off) }
    fn ldrsh_w(&mut self, rt: Reg, rn: Reg, off: u32) { self.ldst(0x79C0_0000, rt, rn, off) }
    fn ldrsh_x(&mut self, rt: Reg, rn: Reg, off: u32) { self.ldst(0x7980_0000, rt, rn, off) }
    fn ldrsw(&mut self, rt: Reg, rn: Reg, off: u32) { self.ldst(0xB980_0000, rt, rn, off) }
    fn ldr_d(&mut self, rt: Reg, rn: Reg, off: u32) { self.ldst(0xFD40_0000, rt, rn, off) }
    fn str_d(&mut self, rt: Reg, rn: Reg, off: u32) { self.ldst(0xFD00_0000, rt, rn, off) }
    fn str_s(&mut self, rt: Reg, rn: Reg, off: u32) { self.ldst(0xBD00_0000, rt, rn, off) }

    fn stp_pre(&mut self, rt1: Reg, rt2: Reg, rn: Reg, off: i32, fp: bool) {
        let base = if fp { 0x6D80_0000u32 } else { 0xA980_0000 };
        let imm7 = (off / 8) & 0x7F;
        self.word(base | ((imm7 as u32) << 15) | (rt2.x() << 10) | (rn.x() << 5) | rt1.x());
    }

    fn ldp_post(&mut self, rt1: Reg, rt2: Reg, rn: Reg, off: i32, fp: bool) {
        let base = if fp { 0x6CC0_0000u32 } else { 0xA8C0_0000 };
        let imm7 = (off / 8) & 0x7F;
        self.word(base | ((imm7 as u32) << 15) | (rt2.x() << 10) | (rn.x() << 5) | rt1.x());
    }

    /// emit b.cond with imm19=0, return the word index for later patching
    fn b_cond_fix(&mut self, cc: Cond) -> usize {
        let at = self.pc();
        self.word(0x5400_0000 | cc.bits());
        at
    }

    /// emit b with imm26=0, return the word index for later patching
    fn b_fix(&mut self) -> usize {
        let at = self.pc();
        self.word(0x1400_0000);
        at
    }

    /// emit cbz/cbnz with imm19=0, return the word index for later patching
    fn cb_fix(&mut self, rt: Reg, nz: bool, w: bool) -> usize {
        let at = self.pc();
        let base = match (w, nz) {
            (true, false) => 0x3400_0000,
            (true, true) => 0x3500_0000,
            (false, false) => 0xB400_0000,
            (false, true) => 0xB500_0000,
        };
        self.word(base | rt.x());
        at
    }

    /// patch a fixup word to branch to `target` (word index)
    fn patch_fix(&mut self, at: usize, target: usize) {
        let w = u32::from_le_bytes(self.buf[at * 4..at * 4 + 4].try_into().unwrap());
        let off = (target as i64 - at as i64) as u32;
        if (w & 0xFC00_0000) == 0x1400_0000 {
            // b: imm26 at bits 0..25
            self.buf[at * 4..at * 4 + 4]
                .copy_from_slice(&(0x1400_0000 | (off & 0x3FF_FFFF)).to_le_bytes());
        } else {
            // b.cond / cbz / cbnz: imm19 at bits 5..23
            let nw = (w & 0xFF00_001F) | ((off & 0x7_FFFF) << 5);
            self.buf[at * 4..at * 4 + 4].copy_from_slice(&nw.to_le_bytes());
        }
    }

    fn blr(&mut self, rn: Reg) {
        self.word(0xD63F_0000 | (rn.x() << 5));
    }

    fn ret(&mut self) {
        self.word(0xD65F_03C0);
    }

    /// call a helper by absolute address (address loaded into x16)
    fn call_helper(&mut self, addr: usize) {
        self.mov_imm(HELPER, addr as u64);
        self.blr(HELPER);
    }

    /// save x29/x30 + window regs (x19-x28, d8-d15); pin vm in x19, frame.base
    /// in x28. x30/lr MUST be saved: blr helper calls clobber it.
    fn prologue(&mut self, save_fp: bool) {
        self.stp_pre(Reg::X29, Reg::X30, Reg::SP, -16, false);
        self.mov(Reg::X29, Reg::SP);
        self.stp_pre(VM, Reg::X20, Reg::SP, -16, false);
        self.stp_pre(Reg::X21, Reg::X22, Reg::SP, -16, false);
        self.stp_pre(Reg::X23, Reg::X24, Reg::SP, -16, false);
        self.stp_pre(Reg::X25, Reg::X26, Reg::SP, -16, false);
        self.stp_pre(Reg::X27, FRAME_BASE, Reg::SP, -16, false);
        // d8-d15 are only touched when the function has float operands crossing
        // a block boundary; int-only functions skip the fp save (regs untouched)
        if save_fp {
            self.stp_pre(Reg::D8, Reg::D9, Reg::SP, -16, true);
            self.stp_pre(Reg::D10, Reg::D11, Reg::SP, -16, true);
            self.stp_pre(Reg::D12, Reg::D13, Reg::SP, -16, true);
            self.stp_pre(Reg::D14, Reg::D15, Reg::SP, -16, true);
        }
        self.mov(VM, ARG0);
        self.ldr_x(FRAME_BASE, VM, L::VM_CUR as u32);
        self.ldr_x(FRAME_BASE, FRAME_BASE, L::FRAME_BASE as u32);
    }

    fn epilogue(&mut self, save_fp: bool) {
        if save_fp {
            self.ldp_post(Reg::D14, Reg::D15, Reg::SP, 16, true);
            self.ldp_post(Reg::D12, Reg::D13, Reg::SP, 16, true);
            self.ldp_post(Reg::D10, Reg::D11, Reg::SP, 16, true);
            self.ldp_post(Reg::D8, Reg::D9, Reg::SP, 16, true);
        }
        self.ldp_post(Reg::X27, FRAME_BASE, Reg::SP, 16, false);
        self.ldp_post(Reg::X25, Reg::X26, Reg::SP, 16, false);
        self.ldp_post(Reg::X23, Reg::X24, Reg::SP, 16, false);
        self.ldp_post(Reg::X21, Reg::X22, Reg::SP, 16, false);
        self.ldp_post(VM, Reg::X20, Reg::SP, 16, false);
        self.ldp_post(Reg::X29, Reg::X30, Reg::SP, 16, false);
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
/// data (kept alive for jh_br_table_static's entry pointer).
pub struct CompiledArm64 {
    entries: Vec<*const u8>,
    bte: Vec<jit::BrTableEntry>,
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

/// Canonical NaN bit patterns (spec constants; same as interp's).
const F32_CANONICAL_NAN: u32 = 0x7FC0_0000;
const F64_CANONICAL_NAN: u64 = 0x7FF8_0000_0000_0000;

/// Trapping float->int trunc bounds (hi, lo, lo_cond) as source-width bit
/// patterns; valid iff !lo_cond(a,lo) && a<hi. Signed i32 from f64: trap on
/// a<=lo-1 (a=lo-0.5 truncs to lo, valid); other combos trap on a<lo.
fn trunc_bounds(src_d: bool, dst_x: bool, unsigned: bool) -> (u64, u64, Cond) {
    let (hi_f, lo_f, lo_le): (f64, f64, bool) = match (dst_x, unsigned) {
        (false, false) => (
            (1u32 << 31) as f64,
            if src_d { -((1u32 << 31) as f64) - 1.0 } else { -((1u32 << 31) as f64) },
            src_d,
        ),
        (false, true) => ((1u64 << 32) as f64, -1.0, true),
        (true, false) => ((1u64 << 63) as f64, -((1u64 << 63) as f64), false),
        (true, true) => ((1u64 << 63) as f64 * 2.0, -1.0, true),
    };
    let cc = if lo_le { Cond::Le } else { Cond::Lt };
    if src_d {
        (hi_f.to_bits(), lo_f.to_bits(), cc)
    } else {
        ((hi_f as f32).to_bits() as u64, (lo_f as f32).to_bits() as u64, cc)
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
enum Loc {
    X(Reg),
    D(Reg),
    /// not in the window (operand stack deeper than 8): memory slot
    Mem(u32),
}

/// Per-function compiler state: encoder + register window.
struct Cx<'a> {
    m: &'a Module,
    f: &'a Func,
    lay: &'a FuncLayout,
    enc: Enc,
    nlocals: u32,
    /// x20+i caches operand depth int_win[i] (-1 = free)
    int_win: [i32; WINDOW],
    /// d8+i caches operand depth fp_win[i] (-1 = free)
    fp_win: [i32; WINDOW],
    depth: u32,
    pc: usize,
    bte: &'a [jit::BrTableEntry],
    br_tables: &'a [(usize, (usize, u32))], // pc -> (bte offset, n)
    trap_fixups: Vec<usize>,
    end_fixups: Vec<usize>,
    /// native-branch fixups: (fixup word idx, target pc) patched once all
    /// block body offsets are known
    br_fixups: Vec<(usize, u32)>,
    /// word offset of this block's body (after the prologue) — native branch
    /// targets land here, skipping the prologue (SP stays balanced)
    body_start: usize,
    /// function has float operands crossing block boundaries -> save d8-d15
    uses_fp: bool,
}

impl<'a> Cx<'a> {

    fn win_loc(&self, d: u32) -> Option<Loc> {
        for i in 0..WINDOW {
            if self.int_win[i] == d as i32 {
                return Some(Loc::X(Reg::win_x(i)));
            }
            if self.fp_win[i] == d as i32 {
                return Some(Loc::D(Reg::win_d(i)));
            }
        }
        None
    }

    /// address of stack slot `c` (c = local index, or nlocals + operand
    /// depth) into x9; payload at [x9, #VAL_PAYLOAD_OFF], tag at [x9]
    fn slot_addr(&mut self, c: u32) {
        let enc = &mut self.enc;
        enc.ldr_x(SCRATCH_A, VM, (L::VM_STACK + L::STACK_PTR) as u32);
        enc.add_shifted(SCRATCH_A, SCRATCH_A, FRAME_BASE, VAL_SIZE_SHIFT, false); // + base*16
        enc.mov_imm_w(SCRATCH_B, c);
        enc.add_shifted(SCRATCH_A, SCRATCH_A, SCRATCH_B, VAL_SIZE_SHIFT, false); // + c*16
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
        self.slot_addr(self.nlocals + d);
        match loc {
            Loc::X(r) => self.enc.str_x(r, SCRATCH_A, L::VAL_PAYLOAD_OFF as u32),
            Loc::D(r) => self.enc.str_d(r, SCRATCH_A, L::VAL_PAYLOAD_OFF as u32),
            Loc::Mem(_) => {}
        }
        self.enc.mov_imm_w(SCRATCH_B, tag_of(ty));
        self.enc.str_w(SCRATCH_B, SCRATCH_A, L::VAL_TAG_OFF as u32);
        for i in 0..WINDOW {
            if self.int_win[i] == d as i32 {
                self.int_win[i] = -1;
            }
            if self.fp_win[i] == d as i32 {
                self.fp_win[i] = -1;
            }
        }
    }

    /// write stack.len, then all window regs back to their stack slots and
    /// empty the window
    fn flush(&mut self) {
        self.emit_store_len();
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
    }

    /// load the top min(depth, WINDOW) operands of block-entry pc into the window
    fn reload(&mut self, pc: usize) {
        self.int_win = [-1; WINDOW];
        self.fp_win = [-1; WINDOW];
        self.depth = self.lay.depth[pc];
        let d0 = self.depth;
        let n = d0.min(WINDOW as u32);
        for i in 0..n {
            let d = if d0 >= WINDOW as u32 { d0 - WINDOW as u32 + i } else { i };
            let ty = self.lay.types[pc][d as usize];
            self.slot_addr(self.nlocals + d);
            match Kind::of(ty) {
                Kind::Float => {
                    let j = self.fp_win.iter().position(|x| *x == -1).unwrap();
                    let r = Reg::win_d(j);
                    self.enc.ldr_d(r, SCRATCH_A, L::VAL_PAYLOAD_OFF as u32);
                    self.fp_win[j] = d as i32;
                }
                _ => {
                    let j = self.int_win.iter().position(|x| *x == -1).unwrap();
                    let r = Reg::win_x(j);
                    self.enc.ldr_x(r, SCRATCH_A, L::VAL_PAYLOAD_OFF as u32);
                    self.int_win[j] = d as i32;
                }
            }
        }
    }

    /// allocate a window reg for `kind`, spilling the oldest entry of that
    /// kind if all 8 are busy
    fn alloc(&mut self, kind: Kind) -> Loc {
        let fp = kind == Kind::Float;
        let win: &mut [i32; WINDOW] = if fp { &mut self.fp_win } else { &mut self.int_win };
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
            Loc::D(Reg::win_d(j))
        } else {
            Loc::X(Reg::win_x(j))
        }
    }

    /// store stack.len = frame.base + nlocals + depth, deferred from push/pop;
    /// exact at every helper (all are preceded by flush()).
    fn emit_store_len(&mut self) {
        let e = &mut self.enc;
        e.mov_imm(SCRATCH_A, (self.nlocals + self.depth) as u64);
        e.add_shifted(SCRATCH_A, FRAME_BASE, SCRATCH_A, 0, false); // + frame.base
        e.str_x(SCRATCH_A, VM, (L::VM_STACK + L::STACK_LEN) as u32);
    }

    /// grow once per block so all spill slots (base+nlocals+maxd+1+WINDOW) fit
    /// in cap; replaces the per-push len==cap check. O(log), cold (deep stacks).
    fn emit_block_grow(&mut self, start: usize, end: usize) {
        let n = self.lay.depth.len();
        let mut maxd = self.lay.depth[start..end].iter().copied().max().unwrap_or(0);
        if end < n {
            maxd = maxd.max(self.lay.depth[end]);
        }
        let needed = self.nlocals + maxd + 1 + WINDOW as u32;
        let e = &mut self.enc;
        let loop_at = e.pc();
        e.ldr_x(SCRATCH_A, VM, (L::VM_STACK + L::STACK_CAP) as u32);
        e.mov_imm(SCRATCH_B, needed as u64);
        e.add_shifted(SCRATCH_B, FRAME_BASE, SCRATCH_B, 0, false); // base + needed
        e.cmp(SCRATCH_A, SCRATCH_B, false);
        let done = e.b_cond_fix(Cond::Hs); // cap >= base+needed -> done
        e.mov(ARG0, VM);
        e.call_helper(haddr!(jit::jh_stack_grow as extern "C" fn(*mut crate::interp::Vm)));
        let back = e.b_fix();
        e.patch_fix(back, loop_at);
        let here = e.pc();
        e.patch_fix(done, here);
    }

    /// push a value staged in `stage` (x10 for int/ref, d0 for float, or an
    /// existing window reg for tee) — evicts the window bottom when full
    fn push_val(&mut self, stage: Loc, ty: ValType) {
        let d = self.depth;
        if d >= WINDOW as u32 {
            // window full: spill the bottom operand (depth d-WINDOW)
            self.spill(d - WINDOW as u32);
        }
        let loc = self.alloc(Kind::of(ty));
        match (loc, stage) {
            (Loc::X(r), Loc::X(s)) => {
                if r != s {
                    self.enc.mov(r, s);
                }
            }
            (Loc::D(r), Loc::D(s)) => {
                if r != s {
                    self.enc.fmov_dd(r, s);
                }
            }
            (Loc::X(r), Loc::Mem(_)) => self.enc.mov(r, INT_STAGE),
            (Loc::D(r), Loc::Mem(_)) => self.enc.fmov_dd(r, FP_STAGE),
            _ => unreachable!("kind mismatch"),
        }
        match loc {
            Loc::X(r) => self.int_win[(r.x() - WIN_X_BASE) as usize] = d as i32,
            Loc::D(r) => self.fp_win[(r.d() - WIN_D_BASE) as usize] = d as i32,
            Loc::Mem(_) => unreachable!(),
        }
        self.depth += 1;
    }

    /// pop the top. If it was spilled (stack deeper than the window) return
    /// Loc::Mem — pop must NOT alloc a window reg here (it would alias a reg a
    /// previous pop's caller still holds); callers materialize via to_reg/to_d.
    fn pop(&mut self) -> (Loc, ValType) {
        let d = self.depth - 1;
        let ty = self.lay.types[self.pc].get(d as usize).copied().unwrap_or(ValType::I32);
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

    /// materialize a loc into a concrete register (loads from memory into
    /// `scratch` if needed)
    fn to_reg(&mut self, loc: Loc, scratch: Reg) -> Reg {
        match loc {
            Loc::X(r) | Loc::D(r) => r,
            Loc::Mem(d) => {
                self.slot_addr(self.nlocals + d);
                self.enc.ldr_x(scratch, SCRATCH_A, L::VAL_PAYLOAD_OFF as u32);
                scratch
            }
        }
    }

    /// materialize a float loc into a D reg. Loc::X here only in dead
    /// polymorphic code; bits moved as-is (never executed).
    fn to_d(&mut self, loc: Loc, scratch: Reg) -> Reg {
        match loc {
            Loc::D(r) => r,
            Loc::Mem(d) => {
                self.slot_addr(self.nlocals + d);
                self.enc.ldr_d(scratch, SCRATCH_A, L::VAL_PAYLOAD_OFF as u32);
                scratch
            }
            Loc::X(r) => {
                self.enc.fmov_xf(scratch, r, true, true); // fmov Dd, Xn (bit move)
                scratch
            }
        }
    }

    /// materialize a popped loc into a concrete register of the right kind
    /// (int/ref -> x10, float -> d0), loading from memory if needed
    fn mat(&mut self, loc: Loc, ty: ValType) -> Reg {
        match Kind::of(ty) {
            Kind::Float => self.to_d(loc, FP_STAGE),
            _ => self.to_reg(loc, INT_STAGE),
        }
    }

    /// branchless canonical-NaN fixup (fcmp sets V iff NaN, fcsel picks
    /// canonical) — matches interp min/max bit-for-bit (hw FMIN/FMAX propagate
    /// the quieted input NaN instead).
    fn fp_nan_canonical(&mut self, r: Reg, d: bool) {
        let bits = if d { F64_CANONICAL_NAN } else { F32_CANONICAL_NAN as u64 };
        self.enc.fcmp(r, r, d);
        self.enc.mov_imm(SCRATCH_B, bits);
        self.enc.fmov_xf(FP_STAGE, SCRATCH_B, true, d);
        self.enc.fcsel(r, FP_STAGE, r, Cond::Vs, d);
    }


    fn store_pc(&mut self, pc: usize) {
        self.enc.ldr_x(SCRATCH_A, VM, L::VM_CUR as u32);
        self.enc.mov_imm(INT_STAGE, pc as u64);
        self.enc.str_x(INT_STAGE, SCRATCH_A, L::FRAME_PC as u32);
    }

    /// set x0 = trap ordinal+1, then the following inline conditional branch
    /// to the trap path carries the code in x0
    fn inline_trap(&mut self, t: crate::interp::Trap) {
        self.enc.mov_imm(RET0, jit::trap_ordinal(t) as u64 + 1);
    }

    /// after a helper that returns trap ordinal+1 in x0: branch to trap path
    fn trap_check(&mut self) {
        let fx = self.enc.cb_fix(RET0, true, false);
        self.trap_fixups.push(fx);
    }

    fn exec_slow(&mut self, pc: usize) {
        self.flush();
        self.enc.mov(ARG0, VM);
        self.enc.mov_imm_w(ARG1, pc as u32);
        self.enc
            .call_helper(haddr!(jit::jh_exec_slow as extern "C" fn(*mut crate::interp::Vm, u32) -> u64));
        self.trap_check();
        self.pc = pc + 1;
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
    fn store_local(&mut self, i: u32, r: Reg, ty: ValType) {
        self.slot_addr(i);
        match Kind::of(ty) {
            Kind::Float => self.enc.str_d(r, SCRATCH_A, L::VAL_PAYLOAD_OFF as u32),
            _ => self.enc.str_x(r, SCRATCH_A, L::VAL_PAYLOAD_OFF as u32),
        }
    }

    /// inline bounds check: addr (zero-ext i32) in x12 + static offset + size;
    /// OOB -> block trap path. Leaves ea in x13, mem base+ea in x10.
    fn emit_mem_check(&mut self, offset: u64, size: u8) {
        self.mem_ptrs(); // x9=inst, x10=mem base, x11=mem len
        // TODO(perf): cache mem base+len in a block-local reg across several
        // accesses instead of 4 loads per op
        // ea = addr + offset; offset==0 (the common case) skips the imm+add
        let ea = if offset == 0 {
            MEM_ADDR
        } else {
            self.enc.mov_imm(EA, offset);
            self.enc.add(EA, MEM_ADDR, EA, false);
            EA
        };
        self.enc.add_imm(SCRATCH_B, ea, size as u32, false); // end
        self.enc.cmp(SCRATCH_B, Reg::X11, false);
        self.inline_trap(crate::interp::Trap::OutOfBoundsMemory);
        let fx = self.enc.b_cond_fix(Cond::Hi); // end > len (unsigned) -> trap
        self.trap_fixups.push(fx);
        self.enc.add(INT_STAGE, INT_STAGE, ea, false); // mem base + ea
    }

    /// instance into x9, mem base into x10, mem len into x11
    fn mem_ptrs(&mut self) {
        self.enc.ldr_x(SCRATCH_A, VM, L::VM_CUR as u32);
        self.enc.ldr_x(SCRATCH_A, SCRATCH_A, L::FRAME_INST as u32);
        self.enc.ldr_x(INT_STAGE, SCRATCH_A, L::INST_MEM_PTR as u32);
        self.enc.ldr_x(Reg::X11, SCRATCH_A, L::INST_MEM_LEN as u32);
    }

    /// globals base pointer into x14
    fn globals_ptr(&mut self) {
        self.enc.ldr_x(SCRATCH_A, VM, L::VM_CUR as u32);
        self.enc.ldr_x(SCRATCH_A, SCRATCH_A, L::FRAME_INST as u32);
        self.enc.ldr_x(SCRATCH_B, SCRATCH_A, L::INST_GLOBALS as u32);
    }


    fn compile_op(&mut self, pc: usize, instr: &Instr) {
        self.pc = pc;
        debug_assert_eq!(self.depth, self.lay.depth[pc]);
        match instr {
            Instr::LocalGet(i) => {
                let ty = self.local_ty(*i);
                let loc = self.alloc(Kind::of(ty));
                self.slot_addr(*i);
                match loc {
                    Loc::X(r) => self.enc.ldr_x(r, SCRATCH_A, L::VAL_PAYLOAD_OFF as u32),
                    Loc::D(r) => self.enc.ldr_d(r, SCRATCH_A, L::VAL_PAYLOAD_OFF as u32),
                    Loc::Mem(_) => unreachable!(),
                }
                self.push_val(loc, ty);
            }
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
            Instr::GlobalGet(i) => {
                let ty = crate::bytecode::global_valtype(self.m, *i);
                self.globals_ptr();
                let off = (*i as usize * L::GLOBAL_SIZE + L::GLOBAL_VAL + L::VAL_PAYLOAD_OFF) as u32;
                match Kind::of(ty) {
                    Kind::Float => {
                        self.enc.ldr_d(FP_STAGE, SCRATCH_B, off);
                        self.push_val(Loc::D(FP_STAGE), ty);
                    }
                    _ => {
                        self.enc.ldr_x(INT_STAGE, SCRATCH_B, off);
                        self.push_val(Loc::X(INT_STAGE), ty);
                    }
                }
            }
            Instr::GlobalSet(i) => {
                let (loc, _) = self.pop();
                self.globals_ptr();
                let off = (*i as usize * L::GLOBAL_SIZE + L::GLOBAL_VAL + L::VAL_PAYLOAD_OFF) as u32;
                match loc {
                    Loc::X(r) => self.enc.str_x(r, SCRATCH_B, off),
                    Loc::D(r) => self.enc.str_d(r, SCRATCH_B, off),
                    Loc::Mem(_) => unreachable!(),
                }
            }
            Instr::I32Const(v) => {
                self.enc.mov_imm_w(INT_STAGE, *v as u32);
                self.push_val(Loc::X(INT_STAGE), ValType::I32);
            }
            Instr::I64Const(v) => {
                self.enc.mov_imm(INT_STAGE, *v as u64);
                self.push_val(Loc::X(INT_STAGE), ValType::I64);
            }
            Instr::F32Const(b) => {
                self.enc.mov_imm_w(INT_STAGE, *b);
                self.enc.fmov_xf(FP_STAGE, INT_STAGE, true, false); // fmov s0, w10
                self.push_val(Loc::D(FP_STAGE), ValType::F32);
            }
            Instr::F64Const(b) => {
                self.enc.mov_imm(INT_STAGE, *b);
                self.enc.fmov_xf(FP_STAGE, INT_STAGE, true, true); // fmov d0, x10
                self.push_val(Loc::D(FP_STAGE), ValType::F64);
            }
            Instr::Drop => {
                self.pop();
            }
            Instr::Select => {
                let ty = self.depth.checked_sub(3).and_then(|i| self.lay.types[pc].get(i as usize)).copied().unwrap_or(ValType::I32);
                if Kind::of(ty) == Kind::Float {
                    // fcsel on the int condition, exactly like the int path
                    let (c, _) = self.pop();
                    let (b, _) = self.pop();
                    let (a, _) = self.pop();
                    let rc = self.to_reg(c, MEM_ADDR);
                    if rc != MEM_ADDR {
                        self.enc.mov_w(MEM_ADDR, rc);
                    }
                    let rb = self.to_d(b, Reg::D1);
                    let ra = self.to_d(a, Reg::D2);
                    self.enc.cmp(MEM_ADDR, Reg::ZR, true); // fcsel reads NZCV
                    self.enc.fcsel(FP_STAGE, ra, rb, Cond::Ne, ty == ValType::F64); // c != 0 -> a
                    self.push_val(Loc::D(FP_STAGE), ty);
                    return;
                }
                let (c, _) = self.pop();
                let (b, _) = self.pop();
                let (a, _) = self.pop();
                let rc = self.to_reg(c, MEM_ADDR);
                if rc != MEM_ADDR {
                    self.enc.mov_w(MEM_ADDR, rc);
                }
                let ra = self.to_reg(a, INT_STAGE);
                let rb = self.to_reg(b, Reg::X11);
                self.enc.cmp(MEM_ADDR, Reg::ZR, true); // csel reads NZCV flags
                self.enc.csel(ra, ra, rb, Cond::Ne, true); // c != 0 -> a
                if ra != INT_STAGE {
                    self.enc.mov(INT_STAGE, ra);
                }
                self.push_val(Loc::X(INT_STAGE), ty);
            }
            Instr::Load { ty, size, signed, offset } => {
                self.compile_load(*ty, *size, *signed, *offset)
            }
            Instr::Store { ty, size, offset } => self.compile_store(*ty, *size, *offset),
            Instr::MemorySize => {
                self.mem_ptrs();
                self.enc.lsr_imm(INT_STAGE, Reg::X11, WASM_PAGE_SHIFT, false); // pages = len/64KiB
                self.push_val(Loc::X(INT_STAGE), ValType::I32);
            }
            Instr::Num(op) => self.compile_num(pc, *op),
            _ => self.exec_slow(pc),
        }
    }

    fn compile_load(&mut self, ty: ValType, size: u8, signed: bool, offset: u64) {
        let (aloc, _) = self.pop();
        let a = self.to_reg(aloc, MEM_ADDR);
        self.enc.mov_w(MEM_ADDR, a); // zero-extend i32 address
        self.emit_mem_check(offset, size);
        match (ty, size, signed) {
            (ValType::I64, 8, _) => self.enc.ldr_x(INT_STAGE, INT_STAGE, 0),
            (ValType::F64, 8, _) => self.enc.ldr_d(FP_STAGE, INT_STAGE, 0),
            (ValType::I32, 4, true) => self.enc.ldrsw(INT_STAGE, INT_STAGE, 0),
            (ValType::I32, 4, false) => self.enc.ldr_w(INT_STAGE, INT_STAGE, 0),
            (ValType::F32, 4, _) => self.enc.ldr_w(INT_STAGE, INT_STAGE, 0),
            (ValType::I32, 2, true) | (ValType::I64, 2, true) => {
                self.enc.ldrsh_x(INT_STAGE, INT_STAGE, 0)
            }
            (ValType::I32, 2, false) | (ValType::I64, 2, false) => {
                self.enc.ldrh(INT_STAGE, INT_STAGE, 0)
            }
            (ValType::I32, 1, true) | (ValType::I64, 1, true) => {
                self.enc.ldrsb_x(INT_STAGE, INT_STAGE, 0)
            }
            (ValType::I32, 1, false) | (ValType::I64, 1, false) => {
                self.enc.ldrb(INT_STAGE, INT_STAGE, 0)
            }
            (ValType::I64, 4, true) => self.enc.ldrsw(INT_STAGE, INT_STAGE, 0),
            (ValType::I64, 4, false) => self.enc.ldr_w(INT_STAGE, INT_STAGE, 0),
            _ => unreachable!("bad load"),
        }
        match ty {
            ValType::F32 => {
                self.enc.fmov_xf(FP_STAGE, INT_STAGE, true, false); // fmov s0, w10
                self.push_val(Loc::D(FP_STAGE), ValType::F32);
            }
            ValType::F64 => self.push_val(Loc::D(FP_STAGE), ValType::F64),
            _ => self.push_val(Loc::X(INT_STAGE), ty),
        }
    }

    fn compile_store(&mut self, ty: ValType, size: u8, offset: u64) {
        let (vloc, vty) = self.pop();
        let (aloc, _) = self.pop();
        let a = self.to_reg(aloc, MEM_ADDR);
        self.enc.mov_w(MEM_ADDR, a); // zero-extend i32 address
        // value: keep D regs as-is; int values (incl. memory-resident) into x15
        let v = match vloc {
            Loc::D(r) => r,
            other => {
                if Kind::of(vty) == Kind::Float {
                    self.to_d(other, FP_STAGE) // Loc::Mem -> ldr_d d0
                } else {
                    let r = self.to_reg(other, Reg::X15);
                    if r != Reg::X15 {
                        self.enc.mov(Reg::X15, r);
                    }
                    Reg::X15
                }
            }
        };
        self.emit_mem_check(offset, size);
        match (ty, size) {
            (ValType::F64, 8) => self.enc.str_d(v, INT_STAGE, 0),
            (ValType::F32, 4) => self.enc.str_s(v, INT_STAGE, 0),
            (_, 8) => self.enc.str_x(Reg::X15, INT_STAGE, 0),
            (_, 4) => self.enc.str_w(Reg::X15, INT_STAGE, 0),
            (_, 2) => self.enc.strh(Reg::X15, INT_STAGE, 0),
            (_, 1) => self.enc.strb(Reg::X15, INT_STAGE, 0),
            _ => unreachable!("bad store"),
        }
    }

    /// Native FP ops + conversions (d8-d15 window); false for int ops (int path
    /// below). Trapping truncs check NaN/range inline -> cold trap path;
    /// trunc_sat = one saturating FCVTAS/AU (NaN->0). Bit-for-bit vs interp.
    fn compile_fp(&mut self, op: NumOp) -> bool {
        use NumOp::*;
        // float relations -> i32. ARM fcmp sets V on unordered (NaN), so the
        // wasm mapping is lt=mi, le=ls (plain le/lt are true for NaN).
        if matches!(op, F32Eq | F32Ne | F32Lt | F32Gt | F32Le | F32Ge
            | F64Eq | F64Ne | F64Lt | F64Gt | F64Le | F64Ge)
        {
            let d = matches!(op, F64Eq | F64Ne | F64Lt | F64Gt | F64Le | F64Ge);
            let (b, _) = self.pop();
            let (a, _) = self.pop();
            let rb = self.to_d(b, Reg::D1);
            let ra = self.to_d(a, Reg::D2);
            self.enc.fcmp(ra, rb, d);
            let cc = match op {
                F32Eq | F64Eq => Cond::Eq,
                F32Ne | F64Ne => Cond::Ne,
                F32Lt | F64Lt => Cond::Mi,
                F32Gt | F64Gt => Cond::Gt,
                F32Le | F64Le => Cond::Ls,
                F32Ge | F64Ge => Cond::Ge,
                _ => unreachable!(),
            };
            self.enc.cset(INT_STAGE, cc, true);
            self.push_val(Loc::X(INT_STAGE), ValType::I32);
            return true;
        }
        match op {
            // fabs/fneg are bit ops; frint* = wasm rounding (p=ceil,m=floor,z=trunc,n=nearest)
            F32Abs | F64Abs | F32Neg | F64Neg | F32Ceil | F64Ceil | F32Floor | F64Floor
            | F32Trunc | F64Trunc | F32Nearest | F64Nearest | F32Sqrt | F64Sqrt => {
                let d = matches!(op, F64Abs | F64Neg | F64Ceil | F64Floor | F64Trunc | F64Nearest | F64Sqrt);
                let (a, _) = self.pop();
                let ra = self.to_d(a, Reg::D1);
                match op {
                    F32Abs | F64Abs => self.enc.fabs(ra, ra, d),
                    F32Neg | F64Neg => self.enc.fneg(ra, ra, d),
                    F32Ceil | F64Ceil => self.enc.frintp(ra, ra, d),
                    F32Floor | F64Floor => self.enc.frintm(ra, ra, d),
                    F32Trunc | F64Trunc => self.enc.frintz(ra, ra, d),
                    F32Nearest | F64Nearest => self.enc.frintn(ra, ra, d),
                    F32Sqrt | F64Sqrt => self.enc.fsqrt(ra, ra, d),
                    _ => unreachable!(),
                }
                self.push_val(Loc::D(ra), if d { ValType::F64 } else { ValType::F32 });
                true
            }
            // float binary
            F32Add | F64Add | F32Sub | F64Sub | F32Mul | F64Mul | F32Div | F64Div
            | F32Min | F64Min | F32Max | F64Max | F32Copysign | F64Copysign => {
                let d = matches!(op, F64Add | F64Sub | F64Mul | F64Div | F64Min | F64Max | F64Copysign);
                let (b, _) = self.pop();
                let (a, _) = self.pop();
                let rb = self.to_d(b, Reg::D1);
                let ra = self.to_d(a, Reg::D2);
                match op {
                    F32Add | F64Add => self.enc.fadd(ra, ra, rb, d),
                    F32Sub | F64Sub => self.enc.fsub(ra, ra, rb, d),
                    F32Mul | F64Mul => self.enc.fmul(ra, ra, rb, d),
                    F32Div | F64Div => self.enc.fdiv(ra, ra, rb, d),
                    F32Min | F64Min => {
                        self.enc.fmin(ra, ra, rb, d);
                        self.fp_nan_canonical(ra, d);
                    }
                    F32Max | F64Max => {
                        self.enc.fmax(ra, ra, rb, d);
                        self.fp_nan_canonical(ra, d);
                    }
                    F32Copysign | F64Copysign => {
                        // |a| with the sign of b: fabs/fneg are bit ops, then
                        // fcsel on b's sign bit (mi = sign set)
                        self.enc.fabs(FP_STAGE, ra, d);
                        self.enc.fneg(Reg::D1, FP_STAGE, d);
                        self.enc.fmov_xf(Reg::X11, rb, false, d);
                        // sign bit is bit 31 for f32 (fmov w zero-extends), bit 63 for f64
                        self.enc.cmp(Reg::X11, Reg::ZR, !d);
                        self.enc.fcsel(ra, Reg::D1, FP_STAGE, Cond::Mi, d);
                    }
                    _ => unreachable!(),
                }
                self.push_val(Loc::D(ra), if d { ValType::F64 } else { ValType::F32 });
                true
            }
            // int -> float (exact IEEE convert, never traps, never NaN)
            F32ConvertI32S | F32ConvertI32U | F32ConvertI64S | F32ConvertI64U
            | F64ConvertI32S | F64ConvertI32U | F64ConvertI64S | F64ConvertI64U => {
                let dst_d = matches!(op, F64ConvertI32S | F64ConvertI32U | F64ConvertI64S | F64ConvertI64U);
                let src_x = matches!(op, F32ConvertI64S | F32ConvertI64U | F64ConvertI64S | F64ConvertI64U);
                let unsigned = matches!(op, F32ConvertI32U | F32ConvertI64U | F64ConvertI32U | F64ConvertI64U);
                let (a, _) = self.pop();
                let ra = self.to_reg(a, INT_STAGE);
                self.enc.scvtf(FP_STAGE, ra, src_x, dst_d, unsigned);
                self.push_val(Loc::D(FP_STAGE), if dst_d { ValType::F64 } else { ValType::F32 });
                true
            }
            // trapping float->int: NaN->invalid conversion, out of [lo,hi)->overflow;
            // FCVTZS/ZU only sees in-range values
            I32TruncF32S | I32TruncF32U | I32TruncF64S | I32TruncF64U
            | I64TruncF32S | I64TruncF32U | I64TruncF64S | I64TruncF64U => {
                let src_d = matches!(op, I32TruncF64S | I32TruncF64U | I64TruncF64S | I64TruncF64U);
                let dst_x = matches!(op, I64TruncF32S | I64TruncF32U | I64TruncF64S | I64TruncF64U);
                let unsigned = matches!(op, I32TruncF32U | I32TruncF64U | I64TruncF32U | I64TruncF64U);
                let (a, _) = self.pop();
                let ra = self.to_d(a, Reg::D1);
                self.enc.fcmp(ra, ra, src_d); // V set iff NaN
                self.inline_trap(crate::interp::Trap::InvalidConversionToInteger);
                let fx = self.enc.b_cond_fix(Cond::Vs);
                self.trap_fixups.push(fx);
                let (hi, lo, lo_cc) = trunc_bounds(src_d, dst_x, unsigned);
                self.enc.mov_imm(SCRATCH_B, hi);
                self.enc.fmov_xf(Reg::D1, SCRATCH_B, true, src_d);
                self.enc.fcmp(ra, Reg::D1, src_d);
                self.inline_trap(crate::interp::Trap::IntegerOverflow);
                let fx = self.enc.b_cond_fix(Cond::Ge); // a >= hi
                self.trap_fixups.push(fx);
                self.enc.mov_imm(SCRATCH_B, lo);
                self.enc.fmov_xf(Reg::D2, SCRATCH_B, true, src_d);
                self.enc.fcmp(ra, Reg::D2, src_d);
                self.inline_trap(crate::interp::Trap::IntegerOverflow);
                // out of range low (NaN already trapped above)
                let fx = self.enc.b_cond_fix(lo_cc);
                self.trap_fixups.push(fx);
                self.enc.fcvtfi(INT_STAGE, ra, src_d, dst_x, unsigned, false);
                self.push_val(Loc::X(INT_STAGE), if dst_x { ValType::I64 } else { ValType::I32 });
                true
            }
            // trunc_sat: FRINTZ (toward zero) then FCVTAS/AU (saturating, NaN->0)
            I32TruncSatF32S | I32TruncSatF32U | I32TruncSatF64S | I32TruncSatF64U
            | I64TruncSatF32S | I64TruncSatF32U | I64TruncSatF64S | I64TruncSatF64U => {
                let src_d = matches!(op, I32TruncSatF64S | I32TruncSatF64U | I64TruncSatF64S | I64TruncSatF64U);
                let dst_x = matches!(op, I64TruncSatF32S | I64TruncSatF32U | I64TruncSatF64S | I64TruncSatF64U);
                let unsigned = matches!(op, I32TruncSatF32U | I32TruncSatF64U | I64TruncSatF32U | I64TruncSatF64U);
                let (a, _) = self.pop();
                let ra = self.to_d(a, Reg::D1);
                self.enc.frintz(ra, ra, src_d);
                self.enc.fcvtfi(INT_STAGE, ra, src_d, dst_x, unsigned, true);
                self.push_val(Loc::X(INT_STAGE), if dst_x { ValType::I64 } else { ValType::I32 });
                true
            }
            // reinterpret: bit moves between int and FP regs
            I32ReinterpretF32 | I64ReinterpretF64 => {
                let d = op == I64ReinterpretF64;
                let (a, _) = self.pop();
                let ra = self.to_d(a, Reg::D1);
                self.enc.fmov_xf(INT_STAGE, ra, false, d);
                self.push_val(Loc::X(INT_STAGE), if d { ValType::I64 } else { ValType::I32 });
                true
            }
            F32ReinterpretI32 | F64ReinterpretI64 => {
                let d = op == F64ReinterpretI64;
                let (a, _) = self.pop();
                let ra = self.to_reg(a, INT_STAGE);
                self.enc.fmov_xf(FP_STAGE, ra, true, d);
                self.push_val(Loc::D(FP_STAGE), if d { ValType::F64 } else { ValType::F32 });
                true
            }
            // f32 <-> f64 width conversion (hardware NaN payload propagation
            // matches the interpreter for quiet NaNs)
            F32DemoteF64 => {
                let (a, _) = self.pop();
                let ra = self.to_d(a, Reg::D1);
                self.enc.fcvt_pd(FP_STAGE, ra, false);
                self.push_val(Loc::D(FP_STAGE), ValType::F32);
                true
            }
            F64PromoteF32 => {
                let (a, _) = self.pop();
                let ra = self.to_d(a, Reg::D1);
                self.enc.fcvt_pd(FP_STAGE, ra, true);
                self.push_val(Loc::D(FP_STAGE), ValType::F64);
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
        let w = matches!(op, I32Eqz | I32Eq | I32Ne | I32LtS | I32LtU | I32GtS | I32GtU
            | I32LeS | I32LeU | I32GeS | I32GeU | I32Clz | I32Ctz | I32Popcnt | I32Add
            | I32Sub | I32Mul | I32DivS | I32DivU | I32RemS | I32RemU | I32And | I32Or
            | I32Xor | I32Shl | I32ShrS | I32ShrU | I32Rotl | I32Rotr | I32Extend8S
            | I32Extend16S | I32WrapI64 | I32TruncF32S | I32TruncF32U | I32TruncF64S
            | I32TruncF64U | I32ReinterpretF32 | I32TruncSatF32S | I32TruncSatF32U
            | I32TruncSatF64S | I32TruncSatF64U);
        // int ops only from here on (FP + conversions handled by compile_fp)
        let native = matches!(
            op,
            I32Eqz | I32Eq | I32Ne | I32LtS | I32LtU | I32GtS | I32GtU | I32LeS | I32LeU
            | I32GeS | I32GeU | I64Eqz | I64Eq | I64Ne | I64LtS | I64LtU | I64GtS | I64GtU
            | I64LeS | I64LeU | I64GeS | I64GeU | I32Clz | I64Clz | I32Ctz | I64Ctz
            | I32Add | I32Sub | I32Mul | I32DivS | I32DivU | I32RemS | I32RemU | I32And
            | I32Or | I32Xor | I32Shl | I32ShrS | I32ShrU | I32Rotl | I32Rotr | I64Add
            | I64Sub | I64Mul | I64DivS | I64DivU | I64RemS | I64RemU | I64And | I64Or
            | I64Xor | I64Shl | I64ShrS | I64ShrU | I64Rotl | I64Rotr | I32Extend8S
            | I32Extend16S | I64Extend8S | I64Extend16S | I64Extend32S | I64ExtendI32S
            | I64ExtendI32U | I32WrapI64
        );
        if !native {
            self.exec_slow(pc);
            return;
        }
        // relations and eqz always produce i32; other ops follow the width
        let push_ty = match op {
            I32Eqz | I64Eqz | I32Eq | I32Ne | I32LtS | I32LtU | I32GtS | I32GtU
            | I32LeS | I32LeU | I32GeS | I32GeU | I64Eq | I64Ne | I64LtS | I64LtU
            | I64GtS | I64GtU | I64LeS | I64LeU | I64GeS | I64GeU => ValType::I32,
            _ => {
                if w {
                    ValType::I32
                } else {
                    ValType::I64
                }
            }
        };
        // push the int result staged in reg `r`
        macro_rules! push_res {
            ($r:expr) => {{
                if $r != INT_STAGE {
                    self.enc.mov(INT_STAGE, $r);
                }
                self.push_val(Loc::X(INT_STAGE), push_ty);
            }};
        }
        match op {
            I32Eqz | I64Eqz => {
                let (a, _) = self.pop();
                let ra = self.to_reg(a, INT_STAGE);
                self.enc.cmp(ra, Reg::ZR, w);
                self.enc.cset(ra, Cond::Eq, w);
                push_res!(ra);
            }
            I32Clz | I64Clz => {
                let (a, _) = self.pop();
                let ra = self.to_reg(a, INT_STAGE);
                self.enc.clz(ra, ra, w);
                push_res!(ra);
            }
            I32Ctz | I64Ctz => {
                let (a, _) = self.pop();
                let ra = self.to_reg(a, INT_STAGE);
                // ctz(x) = clz(rbit(x)); rbit is base ARMv8.0 (the CSSC ctz
                // encoding is ARMv8.1), so this stays native
                self.enc.rbit(ra, ra, w);
                self.enc.clz(ra, ra, w);
                push_res!(ra);
            }
            I32Extend8S | I32Extend16S | I64Extend8S | I64Extend16S | I64Extend32S
            | I64ExtendI32S | I64ExtendI32U | I32WrapI64 => {
                let (a, _) = self.pop();
                let ra = self.to_reg(a, INT_STAGE);
                match op {
                    I32Extend8S => self.enc.sxtb(ra, ra, true),
                    I32Extend16S => self.enc.sxth(ra, ra, true),
                    I64Extend8S => self.enc.sxtb(ra, ra, false),
                    I64Extend16S => self.enc.sxth(ra, ra, false),
                    I64Extend32S | I64ExtendI32S => self.enc.sxtw(ra, ra),
                    I64ExtendI32U | I32WrapI64 => self.enc.mov_w(ra, ra), // zero-extend
                    _ => unreachable!(),
                }
                push_res!(ra);
            }
            I32DivS | I32DivU | I32RemS | I32RemU | I64DivS | I64DivU | I64RemS | I64RemU => {
                let (b, _) = self.pop();
                let (a, _) = self.pop();
                let rb = self.to_reg(b, Reg::X11);
                let ra = self.to_reg(a, INT_STAGE);
                // divide by zero -> trap
                self.inline_trap(crate::interp::Trap::IntegerDivideByZero);
                let fx = self.enc.cb_fix(rb, false, w);
                self.trap_fixups.push(fx);
                let signed = matches!(op, I32DivS | I64DivS);
                if signed {
                    // INT_MIN / -1 -> overflow trap
                    self.enc.mov_imm(
                        SCRATCH_B,
                        if w { (-1i32) as u32 as u64 } else { -1i64 as u64 },
                    );
                    self.enc.cmp(rb, SCRATCH_B, w);
                    let skip = self.enc.b_cond_fix(Cond::Ne); // divisor != -1 -> skip
                    self.enc.mov_imm(
                        Reg::X15,
                        if w { i32::MIN as u32 as u64 } else { i64::MIN as u64 },
                    );
                    self.enc.cmp(ra, Reg::X15, w);
                    self.inline_trap(crate::interp::Trap::IntegerOverflow);
                    let ovf = self.enc.b_cond_fix(Cond::Eq); // dividend == MIN -> trap
                    self.trap_fixups.push(ovf);
                    let here = self.enc.pc();
                    self.enc.patch_fix(skip, here);
                }
                match op {
                    I32DivS | I64DivS => self.enc.sdiv(ra, ra, rb, w),
                    I32DivU | I64DivU => self.enc.udiv(ra, ra, rb, w),
                    I32RemS | I64RemS => {
                        self.enc.mov(Reg::X15, ra);
                        self.enc.sdiv(ra, ra, rb, w);
                        self.enc.msub(ra, rb, ra, Reg::X15, w); // r = a - b*q
                    }
                    I32RemU | I64RemU => {
                        self.enc.mov(Reg::X15, ra);
                        self.enc.udiv(ra, ra, rb, w);
                        self.enc.msub(ra, rb, ra, Reg::X15, w);
                    }
                    _ => unreachable!(),
                }
                push_res!(ra);
            }
            I32Rotl | I32Rotr | I64Rotl | I64Rotr => {
                let (b, _) = self.pop();
                let (a, _) = self.pop();
                let rb = self.to_reg(b, Reg::X11);
                let ra = self.to_reg(a, INT_STAGE);
                if matches!(op, I32Rotl | I64Rotl) {
                    self.enc.neg(rb, rb, w); // rotl(x,n) = ror(x,-n)
                }
                self.enc.shift_var(ShiftKind::Ror, ra, ra, rb, w);
                push_res!(ra);
            }
            I32Shl | I32ShrS | I32ShrU | I64Shl | I64ShrS | I64ShrU => {
                let (b, _) = self.pop();
                let (a, _) = self.pop();
                let rb = self.to_reg(b, Reg::X11);
                let ra = self.to_reg(a, INT_STAGE);
                let kind = match op {
                    I32Shl | I64Shl => ShiftKind::Lsl,
                    I32ShrS | I64ShrS => ShiftKind::Asr,
                    _ => ShiftKind::Lsr,
                };
                self.enc.shift_var(kind, ra, ra, rb, w);
                push_res!(ra);
            }
            I32Eq | I32Ne | I32LtS | I32LtU | I32GtS | I32GtU | I32LeS | I32LeU | I32GeS
            | I32GeU | I64Eq | I64Ne | I64LtS | I64LtU | I64GtS | I64GtU | I64LeS | I64LeU
            | I64GeS | I64GeU => {
                let (b, _) = self.pop();
                let (a, _) = self.pop();
                let rb = self.to_reg(b, Reg::X11);
                let ra = self.to_reg(a, INT_STAGE);
                self.enc.cmp(ra, rb, w);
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
                self.enc.cset(ra, cc, w);
                push_res!(ra);
            }
            _ => {
                // binary ALU: add/sub/mul/and/orr/eor
                let (b, _) = self.pop();
                let (a, _) = self.pop();
                let rb = self.to_reg(b, Reg::X11);
                let ra = self.to_reg(a, INT_STAGE);
                match op {
                    I32Add | I64Add => self.enc.add(ra, ra, rb, w),
                    I32Sub | I64Sub => self.enc.sub(ra, ra, rb, w),
                    I32Mul | I64Mul => self.enc.mul(ra, ra, rb, w),
                    I32And | I64And => self.enc.and(ra, ra, rb, w),
                    I32Or | I64Or => self.enc.orr(ra, ra, rb, w),
                    I32Xor | I64Xor => self.enc.eor(ra, ra, rb, w),
                    _ => unreachable!(),
                }
                push_res!(ra);
            }
        }
    }
}

impl JITBackend for Arm64JIT {
    fn compile_func(&mut self, m: &Module, f: &Func) -> Result<Box<dyn CompiledFunc>, Error> {
        let lay = analyze(m, f);
        // int-only functions never hold a float in the d8-d15 window at a block
        // boundary, so the prologue/epilogue can skip saving those regs
        let uses_fp = lay
            .types
            .iter()
            .flatten()
            .any(|t| matches!(t, ValType::F32 | ValType::F64));
        let n = f.code.len();
        // pre-collect br_table side tables (stable pointers): `bte` holds the
        // static per-target BrInfo (one entry per target + default), aligned
        // with br_tables' (off, n)
        let mut bte: Vec<jit::BrTableEntry> = Vec::new();
        let mut br_tables: Vec<(usize, (usize, u32))> = Vec::new(); // pc -> (bte off, n)
        for (pc, instr) in f.code.iter().enumerate() {
            if let Instr::BrTable { .. } = instr {
                let infos = &lay.brt.iter().find(|(p, _)| *p == pc).unwrap().1;
                br_tables.push((pc, (bte.len(), infos.len() as u32)));
                for bi in infos {
                    bte.push(jit::BrTableEntry {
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
            enc: Enc { buf: Vec::new() },
            nlocals,
            int_win: [-1; 8],
            fp_win: [-1; 8],
            depth: 0,
            pc: 0,
            bte: &bte,
            br_tables: &br_tables,
            trap_fixups: Vec::new(),
            end_fixups: Vec::new(),
            br_fixups: Vec::new(),
            body_start: 0,
            uses_fp,
        };
        // block_off/body_off in word units (enc.pc()); entries are byte addrs
        let mut block_off = alloc::vec![0usize; n];
        let mut body_off = alloc::vec![0usize; n];
        let mut pc = 0;
        while pc < n {
            if !lay.starts[pc] {
                pc += 1;
                continue;
            }
            block_off[pc] = cx.enc.pc();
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
            cx.enc.patch_fix(*fx, body_off[*target as usize]);
        }
        let code = core::mem::take(&mut cx.enc.buf);
        let size = code.len().max(16);
        let base = jit::alloc_code(size)?;
        unsafe {
            core::ptr::copy_nonoverlapping(code.as_ptr(), base as *mut u8, code.len());
        }
        jit::seal_exec(base, size)?;
        // per-pc runner entries (block prologue): nearest block start <= pc
        let mut entries: Vec<*const u8> = Vec::with_capacity(n);
        let mut last = 0usize;
        for pc in 0..n {
            if lay.starts[pc] {
                last = pc;
            }
            entries.push(unsafe { base.add(block_off[last] * 4) as *const u8 });
        }
        Ok(Box::new(CompiledArm64 {
            entries,
            bte,
            _code: code,
        }))
    }
}

/// Compile one fused block covering [start, end); control instructions are
/// terminal. Emits prologue/epilogue and the trap path with fixups.
fn compile_block(cx: &mut Cx, start: usize, end: usize) {
    cx.enc.prologue(cx.uses_fp);
    cx.body_start = cx.enc.pc();
    cx.trap_fixups.clear();
    cx.end_fixups.clear();
    if !cx.lay.reachable[start] {
        // dead code after br/return: trap block
        cx.enc.mov(ARG0, VM);
        cx.enc
            .call_helper(haddr!(jit::jh_unreachable as extern "C" fn(*mut crate::interp::Vm)));
        let fx = cx.enc.b_fix();
        cx.end_fixups.push(fx);
    } else {
        cx.pc = start;
        cx.emit_block_grow(start, end);
        cx.reload(start);
        let mut pc = start;
        let mut terminal = false;
        while pc < end {
            let instr = cx.f.code[pc].clone();
            // TODO(perf): const+binary-ALU immediate fusion (peek pc+1; fold a
            // trailing const into add/sub/mul/and/or/xor/rel as an immediate)
            if crate::bytecode::is_control(&instr) {
                compile_control(cx, pc, &instr);
                terminal = true;
                break;
            }
            cx.compile_op(pc, &instr);
            pc += 1;
        }
        if !terminal {
            cx.flush(); // TODO(perf): block-to-block value passing — skip this
            // flush + the target's reload when the next block's window already
            // matches (fallthrough-only targets)
            if end < cx.lay.starts.len() {
                // native fallthrough to the next block's body (no runner
                // round-trip); `end` is a block start
                let fx = cx.enc.b_fix();
                cx.br_fixups.push((fx, end as u32));
            } else {
                // fallthrough past the function body: return via the runner
                cx.store_pc(end);
                let fx = cx.enc.b_fix();
                cx.end_fixups.push(fx);
            }
        }
    }
    // trap path
    let trap_at = cx.enc.pc();
    for fx in &cx.trap_fixups {
        cx.enc.patch_fix(*fx, trap_at);
    }
    cx.enc.mov(ARG1, RET0);
    cx.enc.mov(ARG0, VM);
    cx.enc
        .call_helper(haddr!(jit::jh_trap as extern "C" fn(*mut crate::interp::Vm, u64)));
    // epilogue
    let epi_at = cx.enc.pc();
    for fx in &cx.end_fixups {
        cx.enc.patch_fix(*fx, epi_at);
    }
    cx.enc.epilogue(cx.uses_fp);
}

/// Compile a terminal control instruction.
fn compile_control(cx: &mut Cx, pc: usize, instr: &Instr) {
    cx.pc = pc;
    match instr {
        Instr::Unreachable => {
            cx.enc.mov(ARG0, VM);
            cx.enc.call_helper(haddr!(jit::jh_unreachable as extern "C" fn(*mut crate::interp::Vm)));
        }
        // Block/Loop/If/End/Jmp are native: ctrl is never read on the JIT path
        // (branches use the static analyze layout), so these just fall through
        // or branch directly to the target block's body — no helper, no runner
        // round-trip.
        Instr::Block { .. } | Instr::Loop { .. } => {
            cx.flush();
            if pc + 1 < cx.lay.starts.len() {
                let fx = cx.enc.b_fix();
                cx.br_fixups.push((fx, (pc + 1) as u32));
            } else {
                cx.store_pc(pc + 1);
                let fx = cx.enc.b_fix();
                cx.end_fixups.push(fx);
            }
        }
        Instr::If { else_pc, .. } => {
            let saved_int = cx.int_win;
            let saved_fp = cx.fp_win;
            let (loc, _) = cx.pop();
            let rc = cx.to_reg(loc, MEM_ADDR);
            if rc != MEM_ADDR {
                cx.enc.mov_w(MEM_ADDR, rc);
            }
            let els = cx.enc.cb_fix(MEM_ADDR, false, true); // cond==0 -> else
            // then (cond!=0): fall through to pc+1
            cx.flush();
            let f1 = cx.enc.b_fix();
            cx.br_fixups.push((f1, (pc + 1) as u32));
            let else_at = cx.enc.pc();
            cx.enc.patch_fix(els, else_at);
            // else: flush + b to else_pc body (restore window first — flush cleared it)
            cx.int_win = saved_int;
            cx.fp_win = saved_fp;
            cx.flush();
            let f2 = cx.enc.b_fix();
            cx.br_fixups.push((f2, *else_pc));
        }
        Instr::Jmp { target } => {
            cx.flush();
            let fx = cx.enc.b_fix();
            cx.br_fixups.push((fx, *target));
        }
        Instr::End => {
            cx.flush();
            if pc + 1 < cx.lay.starts.len() {
                let fx = cx.enc.b_fix();
                cx.br_fixups.push((fx, (pc + 1) as u32));
            } else {
                // function-level End: return via the runner
                cx.store_pc(pc + 1);
                let fx = cx.enc.b_fix();
                cx.end_fixups.push(fx);
            }
        }
        Instr::Br { .. } => {
            if let Some(bi) = cx.lay.br[pc] {
                // native: stack fixup via cold helper, then direct b to target body
                cx.flush();
                cx.enc.mov_imm(ARG1, (cx.nlocals + bi.height) as u64);
                cx.enc.add(ARG1, FRAME_BASE, ARG1, false); // abs height
                cx.enc.mov_imm_w(ARG2, bi.arity);
                cx.enc.mov(ARG0, VM);
                cx.enc.call_helper(
                    haddr!(jit::jh_br_stack as extern "C" fn(*mut crate::interp::Vm, u64, u32)),
                );
                let fx = cx.enc.b_fix();
                cx.br_fixups.push((fx, bi.target));
            } else {
                // func-level label = return
                cx.flush();
                cx.enc.mov(ARG0, VM);
                cx.enc.call_helper(haddr!(jit::jh_ret as extern "C" fn(*mut crate::interp::Vm)));
            }
        }
        Instr::BrIf { .. } => {
            let bi = cx.lay.br[pc];
            let (loc, _) = cx.pop();
            let rc = cx.to_reg(loc, MEM_ADDR);
            if rc != MEM_ADDR {
                cx.enc.mov_w(MEM_ADDR, rc);
            }
            if let Some(bi) = bi {
                // cond==0 falls through to pc+1; cond!=0 takes the native branch.
                // flush() clears the window, so save/restore it around the taken
                // path so the fallthrough can still spill its window.
                let saved_int = cx.int_win;
                let saved_fp = cx.fp_win;
                let fall = cx.enc.cb_fix(MEM_ADDR, false, true);
                cx.flush();
                cx.enc.mov_imm(ARG1, (cx.nlocals + bi.height) as u64);
                cx.enc.add(ARG1, FRAME_BASE, ARG1, false);
                cx.enc.mov_imm_w(ARG2, bi.arity);
                cx.enc.mov(ARG0, VM);
                cx.enc.call_helper(
                    haddr!(jit::jh_br_stack as extern "C" fn(*mut crate::interp::Vm, u64, u32)),
                );
                let fx = cx.enc.b_fix();
                cx.br_fixups.push((fx, bi.target));
                let fall_at = cx.enc.pc();
                cx.enc.patch_fix(fall, fall_at);
                cx.int_win = saved_int;
                cx.fp_win = saved_fp;
                cx.flush();
                let fx2 = cx.enc.b_fix();
                cx.br_fixups.push((fx2, (pc + 1) as u32));
            } else {
                let fall = cx.enc.cb_fix(MEM_ADDR, false, true);
                let saved_int = cx.int_win;
                let saved_fp = cx.fp_win;
                let saved_depth = cx.depth;
                cx.flush();
                cx.enc.mov(ARG0, VM);
                cx.enc.call_helper(haddr!(jit::jh_ret as extern "C" fn(*mut crate::interp::Vm)));
                let taken_end = cx.enc.b_fix();
                cx.end_fixups.push(taken_end);
                let fall_at = cx.enc.pc();
                cx.enc.patch_fix(fall, fall_at);
                cx.int_win = saved_int;
                cx.fp_win = saved_fp;
                cx.depth = saved_depth;
                cx.store_pc(pc + 1);
                cx.flush();
                let fall_end = cx.enc.b_fix();
                cx.end_fixups.push(fall_end);
            }
        }
        Instr::BrTable { .. } => {
            // static per-target dispatch (no ctrl read); sets frame.pc, exits to runner
            cx.flush();
            let (off, n) = cx
                .br_tables
                .iter()
                .find(|(p, _)| *p == pc)
                .map(|(_, v)| *v)
                .expect("br_table side entry");
            let ptr = cx.bte.as_ptr() as usize + off * core::mem::size_of::<jit::BrTableEntry>();
            cx.enc.mov(ARG0, VM);
            cx.enc.mov_imm(ARG1, ptr as u64);
            cx.enc.mov_imm_w(ARG2, n);
            cx.enc.call_helper(
                haddr!(jit::jh_br_table_static as extern "C" fn(*mut crate::interp::Vm, *const jit::BrTableEntry, u32)),
            );
        }
        Instr::Return => {
            cx.flush();
            cx.enc.mov(ARG0, VM);
            cx.enc.call_helper(haddr!(jit::jh_ret as extern "C" fn(*mut crate::interp::Vm)));
        }
        Instr::Call { func } => {
            cx.flush();
            cx.enc.mov(ARG0, VM);
            cx.enc.mov_imm_w(ARG1, pc as u32);
            cx.enc.mov_imm_w(ARG2, *func);
            cx.enc.call_helper(
                haddr!(jit::jh_call as extern "C" fn(*mut crate::interp::Vm, u32, u32) -> u64),
            );
            cx.trap_check();
        }
        Instr::CallIndirect { typeidx, table } => {
            cx.flush();
            cx.enc.mov(ARG0, VM);
            cx.enc.mov_imm_w(ARG1, pc as u32);
            cx.enc.mov_imm_w(ARG2, *typeidx);
            cx.enc.mov_imm_w(ARG3, *table);
            cx.enc.call_helper(
                haddr!(jit::jh_call_indirect as extern "C" fn(*mut crate::interp::Vm, u32, u32, u32) -> u64),
            );
            cx.trap_check();
        }
        _ => unreachable!("not a control instr"),
    }
    let fx = cx.enc.b_fix();
    cx.end_fixups.push(fx);
}
