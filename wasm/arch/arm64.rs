//! arm64 JIT emitter: register file + instruction encodings behind the
//! shared driver's [`JITBackend`] trait.

use alloc::vec::Vec;

use crate::interp::layout as L;
use crate::jit::{AluOp, Cond, FRel, JITBackend, ShiftKind};
use crate::Error;

/// arm64 registers (named, no raw numbers). X18 is deliberately ABSENT:
/// it is reserved on all aarch64 moosk builds (clang `-ffixed-x18`, rustc
/// `+reserve-x18`) because an arm64 macOS host zeroes x18 on
/// preemption/signal resume, so JIT-compiled guest code must never
/// allocate it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Reg {
    X0,
    X1,
    X2,
    X3,
    X4,
    X5,
    X6,
    X7,
    X8,
    X9,
    X10,
    X11,
    X12,
    X13,
    X14,
    X15,
    X16,
    X17,
    X19,
    X20,
    X21,
    X22,
    X23,
    X24,
    X25,
    X26,
    X27,
    X28,
    X29,
    X30,
    SP,
    ZR,
    D0,
    D1,
    D2,
    D3,
    D4,
    D5,
    D6,
    D7,
    D8,
    D9,
    D10,
    D11,
    D12,
    D13,
    D14,
    D15,
}

impl Reg {
    fn x(self) -> u32 {
        match self {
            Reg::X0 => 0,
            Reg::X1 => 1,
            Reg::X2 => 2,
            Reg::X3 => 3,
            Reg::X4 => 4,
            Reg::X5 => 5,
            Reg::X6 => 6,
            Reg::X7 => 7,
            Reg::X8 => 8,
            Reg::X9 => 9,
            Reg::X10 => 10,
            Reg::X11 => 11,
            Reg::X12 => 12,
            Reg::X13 => 13,
            Reg::X14 => 14,
            Reg::X15 => 15,
            Reg::X16 => 16,
            Reg::X17 => 17,
            Reg::X19 => 19,
            Reg::X20 => 20,
            Reg::X21 => 21,
            Reg::X22 => 22,
            Reg::X23 => 23,
            Reg::X24 => 24,
            Reg::X25 => 25,
            Reg::X26 => 26,
            Reg::X27 => 27,
            Reg::X28 => 28,
            Reg::X29 => 29,
            Reg::X30 => 30,
            Reg::SP => 31,
            Reg::ZR => 31,
            Reg::D0 => 0,
            Reg::D1 => 1,
            Reg::D2 => 2,
            Reg::D3 => 3,
            Reg::D4 => 4,
            Reg::D5 => 5,
            Reg::D6 => 6,
            Reg::D7 => 7,
            Reg::D8 => 8,
            Reg::D9 => 9,
            Reg::D10 => 10,
            Reg::D11 => 11,
            Reg::D12 => 12,
            Reg::D13 => 13,
            Reg::D14 => 14,
            Reg::D15 => 15,
        }
    }
    fn w(self) -> u32 {
        self.x()
    }
    fn d(self) -> u32 {
        self.x()
    }
}

impl Cond {
    fn bits(self) -> u32 {
        match self {
            Cond::Eq => 0,
            Cond::Ne => 1,
            Cond::Hs => 2,
            Cond::Lo => 3,
            Cond::Mi => 4,
            Cond::Pl => 5,
            Cond::Vs => 6,
            Cond::Vc => 7,
            Cond::Hi => 8,
            Cond::Ls => 9,
            Cond::Ge => 0xA,
            Cond::Lt => 0xB,
            Cond::Gt => 0xC,
            Cond::Le => 0xD,
        }
    }
}

/// Canonical NaN bit patterns (spec constants; same as interp's).
const F32_CANONICAL_NAN: u32 = 0x7FC0_0000;
const F64_CANONICAL_NAN: u64 = 0x7FF8_0000_0000_0000;

/// wasm float relation -> arm64 cond (fcmp sets V on unordered/NaN, so the
/// wasm mapping is lt=mi, le=ls; plain le/lt are true for NaN).
fn fcond(rel: FRel) -> Cond {
    match rel {
        FRel::Eq => Cond::Eq,
        FRel::Ne => Cond::Ne,
        FRel::Lt => Cond::Mi,
        FRel::Gt => Cond::Gt,
        FRel::Le => Cond::Ls,
        FRel::Ge => Cond::Ge,
        FRel::Nan => Cond::Vs,
    }
}

pub struct Arm64JIT {
    pub buf: Vec<u8>,
}

impl Arm64JIT {
    pub fn new() -> Result<Arm64JIT, Error> {
        Ok(Arm64JIT { buf: Vec::new() })
    }

    fn word(&mut self, w: u32) {
        self.buf.extend_from_slice(&w.to_le_bytes());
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
        self.word(0x7280_0000 | (hw << 21) | ((imm >> shift) & 0xFFFF) << 5 | rd.w());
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

    fn add_shifted(&mut self, rd: Reg, rn: Reg, rm: Reg, amount: u32, w: bool) {
        let base = if w { 0x0B00_0000 } else { 0x8B00_0000 };
        self.word(base | (amount << 10) | (rm.x() << 16) | (rn.x() << 5) | rd.x());
    }

    fn add_imm(&mut self, rd: Reg, rn: Reg, imm: u32, w: bool) {
        let base = if w { 0x1100_0000 } else { 0x9100_0000 };
        self.word(base | ((imm & 0xFFF) << 10) | (rn.x() << 5) | rd.x());
    }

    /// add/sub with a raw 12-bit immediate (optionally <<12); and/orr/eor
    /// take *logical* immediates (a compressed bitmask encoding — arbitrary
    /// values are not encodable), so those materialize into x15 and use the
    /// register form
    fn alu_imm(&mut self, op: AluOp, rd: Reg, rn: Reg, imm: u64, w: bool) {
        let v = if w { imm as u32 as u64 } else { imm };
        let sf = if w { 0 } else { 0x8000_0000 };
        let rbase = match op {
            AluOp::Add => 0x8B00_0000,
            AluOp::Sub => 0xCB00_0000,
            AluOp::And => 0x8A00_0000,
            AluOp::Or => 0xAA00_0000,
            AluOp::Xor => 0xCA00_0000,
        } | sf;
        match op {
            AluOp::Add | AluOp::Sub => {
                let base = if matches!(op, AluOp::Add) {
                    0x1100_0000
                } else {
                    0x5100_0000
                } | sf;
                if v <= 0xFFF {
                    self.word(base | ((v as u32) << 10) | (rn.x() << 5) | rd.x());
                } else if v & 0xFFF == 0 && (v >> 12) <= 0xFFF {
                    self.word(
                        base | (1 << 22) | (((v >> 12) as u32) << 10) | (rn.x() << 5) | rd.x(),
                    );
                } else {
                    self.mov_imm(Reg::X15, v);
                    self.word(rbase | (Reg::X15.x() << 16) | (rn.x() << 5) | rd.x());
                }
            }
            _ => {
                self.mov_imm(Reg::X15, v);
                self.word(rbase | (Reg::X15.x() << 16) | (rn.x() << 5) | rd.x());
            }
        }
    }

    /// cmp (subs zr) against a 12-bit immediate, else materialize into x15
    fn cmp_imm(&mut self, rn: Reg, imm: u64, w: bool) {
        let v = if w { imm as u32 as u64 } else { imm };
        let base = if w { 0x7100_001F } else { 0xF100_001F };
        if v <= 0xFFF {
            self.word(base | ((v as u32) << 10) | (rn.x() << 5));
        } else if v & 0xFFF == 0 && (v >> 12) <= 0xFFF {
            self.word(base | (1 << 22) | (((v >> 12) as u32) << 10) | (rn.x() << 5));
        } else {
            self.mov_imm(Reg::X15, v);
            self.cmp(rn, Reg::X15, w);
        }
    }

    /// shift by immediate: lsl/lsr = UBFM, asr = SBFM, ror = EXTR rd, rn, rn
    fn shift_imm(&mut self, kind: ShiftKind, rd: Reg, rn: Reg, amount: u32, w: bool) {
        let sh = amount & if w { 31 } else { 63 };
        match kind {
            ShiftKind::Lsl => {
                // lsl #sh = ubfm rd, rn, #(width-sh) mod width, #(width-1-sh)
                let m = if w { 32u32 } else { 64 };
                let immr = (m - sh) % m;
                let imms = m - 1 - sh;
                let base = if w { 0x5300_0000 } else { 0xD340_0000 };
                self.word(base | (immr << 16) | (imms << 10) | (rn.x() << 5) | rd.x());
            }
            ShiftKind::Lsr => {
                let base = if w { 0x5300_0000 } else { 0xD340_0000 };
                let imms = if w { 31 } else { 63 };
                self.word(base | (sh << 16) | (imms << 10) | (rn.x() << 5) | rd.x());
            }
            ShiftKind::Asr => {
                let base = if w { 0x1300_0000 } else { 0x9340_0000 };
                let imms = if w { 31 } else { 63 };
                self.word(base | (sh << 16) | (imms << 10) | (rn.x() << 5) | rd.x());
            }
            ShiftKind::Ror => {
                // extr rd, rn, rn, #sh
                let base = if w { 0x1380_0000 } else { 0x9380_0000 };
                self.word(base | (rn.x() << 16) | (sh << 10) | (rn.x() << 5) | rd.x());
            }
        }
    }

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

    fn lsr_imm(&mut self, rd: Reg, rn: Reg, imm: u32, w: bool) {
        let (base, imms) = if w {
            (0x5300_0000, 31)
        } else {
            (0xD340_0000, 63)
        }; // UBFM: N must equal sf
        self.word(base | (imm << 16) | (imms << 10) | (rn.x() << 5) | rd.x());
    }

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
    fn fadd(&mut self, rd: Reg, rn: Reg, rm: Reg, d: bool) {
        self.fp3(0x1E20_2800, 0x1E60_2800, rd, rn, rm, d)
    }
    fn fsub(&mut self, rd: Reg, rn: Reg, rm: Reg, d: bool) {
        self.fp3(0x1E20_3800, 0x1E60_3800, rd, rn, rm, d)
    }
    fn fmul(&mut self, rd: Reg, rn: Reg, rm: Reg, d: bool) {
        self.fp3(0x1E20_0800, 0x1E60_0800, rd, rn, rm, d)
    }
    fn fdiv(&mut self, rd: Reg, rn: Reg, rm: Reg, d: bool) {
        self.fp3(0x1E20_1800, 0x1E60_1800, rd, rn, rm, d)
    }
    fn fmin(&mut self, rd: Reg, rn: Reg, rm: Reg, d: bool) {
        self.fp3(0x1E20_5800, 0x1E60_5800, rd, rn, rm, d)
    }
    fn fmax(&mut self, rd: Reg, rn: Reg, rm: Reg, d: bool) {
        self.fp3(0x1E20_4800, 0x1E60_4800, rd, rn, rm, d)
    }

    /// two-FP-reg op: fop Sd/Dd, Sn/Dn
    fn fp2(&mut self, base_s: u32, base_d: u32, rd: Reg, rn: Reg, d: bool) {
        let base = if d { base_d } else { base_s };
        self.word(base | (rn.d() << 5) | rd.d());
    }
    fn fsqrt(&mut self, rd: Reg, rn: Reg, d: bool) {
        self.fp2(0x1E21_C000, 0x1E61_C000, rd, rn, d)
    }
    fn fabs(&mut self, rd: Reg, rn: Reg, d: bool) {
        self.fp2(0x1E20_C000, 0x1E60_C000, rd, rn, d)
    }
    fn fneg(&mut self, rd: Reg, rn: Reg, d: bool) {
        self.fp2(0x1E21_4000, 0x1E61_4000, rd, rn, d)
    }
    fn frintn(&mut self, rd: Reg, rn: Reg, d: bool) {
        self.fp2(0x1E24_4000, 0x1E64_4000, rd, rn, d)
    }
    fn frintp(&mut self, rd: Reg, rn: Reg, d: bool) {
        self.fp2(0x1E24_C000, 0x1E64_C000, rd, rn, d)
    }
    fn frintm(&mut self, rd: Reg, rn: Reg, d: bool) {
        self.fp2(0x1E25_4000, 0x1E65_4000, rd, rn, d)
    }
    fn frintz(&mut self, rd: Reg, rn: Reg, d: bool) {
        self.fp2(0x1E25_C000, 0x1E65_C000, rd, rn, d)
    }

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
        assert!(
            off.is_multiple_of(scale) && off / scale < 4096,
            "ldst offset out of range"
        );
        self.word(base | ((off / scale) << 10) | (rn.x() << 5) | rt.x());
    }

    fn ldr_x(&mut self, rt: Reg, rn: Reg, off: u32) {
        self.ldst(0xF940_0000, rt, rn, off)
    }
    fn str_x(&mut self, rt: Reg, rn: Reg, off: u32) {
        self.ldst(0xF900_0000, rt, rn, off)
    }
    fn ldr_w(&mut self, rt: Reg, rn: Reg, off: u32) {
        self.ldst(0xB940_0000, rt, rn, off)
    }
    fn str_w(&mut self, rt: Reg, rn: Reg, off: u32) {
        self.ldst(0xB900_0000, rt, rn, off)
    }
    fn ldrb(&mut self, rt: Reg, rn: Reg, off: u32) {
        self.ldst(0x3940_0000, rt, rn, off)
    }
    fn strb(&mut self, rt: Reg, rn: Reg, off: u32) {
        self.ldst(0x3900_0000, rt, rn, off)
    }
    fn ldrh(&mut self, rt: Reg, rn: Reg, off: u32) {
        self.ldst(0x7940_0000, rt, rn, off)
    }
    fn strh(&mut self, rt: Reg, rn: Reg, off: u32) {
        self.ldst(0x7900_0000, rt, rn, off)
    }
    fn ldrsb_w(&mut self, rt: Reg, rn: Reg, off: u32) {
        self.ldst(0x39C0_0000, rt, rn, off)
    }
    fn ldrsb_x(&mut self, rt: Reg, rn: Reg, off: u32) {
        self.ldst(0x3980_0000, rt, rn, off)
    }
    fn ldrsh_w(&mut self, rt: Reg, rn: Reg, off: u32) {
        self.ldst(0x79C0_0000, rt, rn, off)
    }
    fn ldrsh_x(&mut self, rt: Reg, rn: Reg, off: u32) {
        self.ldst(0x7980_0000, rt, rn, off)
    }
    fn ldrsw(&mut self, rt: Reg, rn: Reg, off: u32) {
        self.ldst(0xB980_0000, rt, rn, off)
    }
    fn ldr_d(&mut self, rt: Reg, rn: Reg, off: u32) {
        self.ldst(0xFD40_0000, rt, rn, off)
    }
    fn str_d(&mut self, rt: Reg, rn: Reg, off: u32) {
        self.ldst(0xFD00_0000, rt, rn, off)
    }
    fn str_s(&mut self, rt: Reg, rn: Reg, off: u32) {
        self.ldst(0xBD00_0000, rt, rn, off)
    }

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

    fn blr(&mut self, rn: Reg) {
        self.word(0xD63F_0000 | (rn.x() << 5));
    }

    fn ret(&mut self) {
        self.word(0xD65F_03C0);
    }

    /// branchless canonical-NaN fixup (fcmp sets V iff NaN, fcsel picks canon)
    fn canonicalize_nan(&mut self, r: Reg, d: bool) {
        let bits = if d {
            F64_CANONICAL_NAN
        } else {
            F32_CANONICAL_NAN as u64
        };
        self.fcmp(r, r, d);
        self.mov_imm(Reg::X14, bits);
        self.fmov_xf(Reg::D0, Reg::X14, true, d);
        self.fcsel(r, Reg::D0, r, Cond::Vs, d);
    }
}
impl JITBackend for Arm64JIT {
    type Reg = Reg;

    // logical roles -> physical regs (arm64 ABI: x19-x28 + d8-d15 callee-saved)
    const VM: Reg = Reg::X19;
    const FRAME_BASE: Reg = Reg::X28;
    const FRAME_PTR: Reg = Reg::X27; // stack.ptr + frame_base*16
    const ZR: Reg = Reg::ZR;
    const RET0: Reg = Reg::X0;
    const SCRATCH_A: Reg = Reg::X9;
    const SCRATCH_B: Reg = Reg::X14;
    const SCRATCH_C: Reg = Reg::X11;
    const SCRATCH_D: Reg = Reg::X15;
    const INT_STAGE: Reg = Reg::X10;
    const MEM_ADDR: Reg = Reg::X12;
    const EA: Reg = Reg::X13;
    const HELPER: Reg = Reg::X16;
    const FP_STAGE: Reg = Reg::D0;
    const FP_SCRATCH_A: Reg = Reg::D1;
    const FP_SCRATCH_B: Reg = Reg::D2;

    fn fresh(&self) -> Self {
        Arm64JIT { buf: Vec::new() }
    }
    fn arg(i: usize) -> Reg {
        [Reg::X0, Reg::X1, Reg::X2, Reg::X3, Reg::X4, Reg::X5][i]
    }
    fn win_x(i: usize) -> Reg {
        [
            Reg::X20,
            Reg::X21,
            Reg::X22,
            Reg::X23,
            Reg::X24,
            Reg::X25,
            Reg::X26,
        ][i]
    }
    fn win_d(i: usize) -> Reg {
        [
            Reg::D8,
            Reg::D9,
            Reg::D10,
            Reg::D11,
            Reg::D12,
            Reg::D13,
            Reg::D14,
            Reg::D15,
        ][i]
    }
    fn int_win_idx(r: Reg) -> usize {
        (r.x() - 20) as usize
    }
    fn fp_win_idx(r: Reg) -> usize {
        (r.d() - 8) as usize
    }

    fn pc(&self) -> usize {
        self.buf.len() / 4
    }
    fn take_code(&mut self) -> Vec<u8> {
        core::mem::take(&mut self.buf)
    }

    fn mov(&mut self, rd: Reg, rm: Reg) {
        self.word(0xAA00_03E0 | (rm.x() << 16) | rd.x()); // orr rd, zr, rm
    }
    fn mov_w(&mut self, rd: Reg, rm: Reg) {
        self.word(0x2A00_03E0 | (rm.w() << 16) | rd.w()); // 32-bit mov, zero-extends
    }
    fn mov_imm(&mut self, rd: Reg, v: u64) {
        self.movz(rd, v, 0);
        for shift in [16, 32, 48] {
            if (v >> shift) != 0 {
                self.movk(rd, v, shift);
            }
        }
    }
    fn mov_imm_w(&mut self, rd: Reg, v: u32) {
        self.movz_w(rd, v);
        if v >> 16 != 0 {
            self.movk_w(rd, v, 16);
        }
    }
    fn add(&mut self, rd: Reg, rn: Reg, rm: Reg, w: bool) {
        Arm64JIT::add(self, rd, rn, rm, w)
    }
    fn sub(&mut self, rd: Reg, rn: Reg, rm: Reg, w: bool) {
        Arm64JIT::sub(self, rd, rn, rm, w)
    }
    fn and(&mut self, rd: Reg, rn: Reg, rm: Reg, w: bool) {
        Arm64JIT::and(self, rd, rn, rm, w)
    }
    fn orr(&mut self, rd: Reg, rn: Reg, rm: Reg, w: bool) {
        Arm64JIT::orr(self, rd, rn, rm, w)
    }
    fn eor(&mut self, rd: Reg, rn: Reg, rm: Reg, w: bool) {
        Arm64JIT::eor(self, rd, rn, rm, w)
    }
    fn mul(&mut self, rd: Reg, rn: Reg, rm: Reg, w: bool) {
        Arm64JIT::mul(self, rd, rn, rm, w)
    }
    fn add_shifted(&mut self, rd: Reg, rn: Reg, rm: Reg, amount: u32, w: bool) {
        Arm64JIT::add_shifted(self, rd, rn, rm, amount, w)
    }
    fn add_imm(&mut self, rd: Reg, rn: Reg, imm: u32, w: bool) {
        Arm64JIT::add_imm(self, rd, rn, imm, w)
    }
    fn alu_imm(&mut self, op: AluOp, rd: Reg, rn: Reg, imm: u64, w: bool) {
        Arm64JIT::alu_imm(self, op, rd, rn, imm, w)
    }
    fn cmp_imm(&mut self, rn: Reg, imm: u64, w: bool) {
        Arm64JIT::cmp_imm(self, rn, imm, w)
    }
    fn shift_imm(&mut self, kind: ShiftKind, rd: Reg, rn: Reg, amount: u32, w: bool) {
        Arm64JIT::shift_imm(self, kind, rd, rn, amount, w)
    }
    fn neg(&mut self, rd: Reg, rm: Reg, w: bool) {
        self.sub(rd, Reg::ZR, rm, w)
    }
    fn shift_var(&mut self, kind: ShiftKind, rd: Reg, rn: Reg, rm: Reg, w: bool) {
        Arm64JIT::shift_var(self, kind, rd, rn, rm, w)
    }
    fn lsr_imm(&mut self, rd: Reg, rn: Reg, imm: u32, w: bool) {
        Arm64JIT::lsr_imm(self, rd, rn, imm, w)
    }
    fn sxtb(&mut self, rd: Reg, rn: Reg, w: bool) {
        Arm64JIT::sxtb(self, rd, rn, w)
    }
    fn sxth(&mut self, rd: Reg, rn: Reg, w: bool) {
        Arm64JIT::sxth(self, rd, rn, w)
    }
    fn sxtw(&mut self, rd: Reg, rn: Reg) {
        Arm64JIT::sxtw(self, rd, rn)
    }
    fn clz(&mut self, rd: Reg, rn: Reg, w: bool) {
        Arm64JIT::clz(self, rd, rn, w)
    }
    fn ctz(&mut self, rd: Reg, rn: Reg, w: bool) {
        // ctz(x) = clz(rbit(x)); rbit is base ARMv8.0 (the CSSC ctz
        // encoding is ARMv8.1), so this stays native
        self.rbit(rd, rn, w);
        self.clz(rd, rn, w);
    }
    fn popcnt(&mut self, rd: Reg, rn: Reg, _w: bool) {
        // cnt per byte + horizontal sum of the low 8 bytes (the 64-bit
        // value; i32 values are zero-extended in x regs); result <= 64
        // fits in the low byte, moved out via 32-bit fmov (zero-extends)
        let t = rd; // reuse the lane: fmov d, x; cnt; addv; fmov w, s
        self.fmov_xf(t, rn, true, true);
        self.word(0x4E20_5800 | (t.d() << 5) | t.d()); // cnt v.16b, v.16b
        self.word(0x0E31_B800 | (t.d() << 5) | t.d()); // addv b, v.8b
        self.fmov_xf(rd, t, false, false); // fmov w, s (zero-extends)
    }
    fn sdiv(&mut self, rd: Reg, rn: Reg, rm: Reg, w: bool) {
        Arm64JIT::sdiv(self, rd, rn, rm, w)
    }
    fn udiv(&mut self, rd: Reg, rn: Reg, rm: Reg, w: bool) {
        Arm64JIT::udiv(self, rd, rn, rm, w)
    }
    fn msub(&mut self, rd: Reg, rn: Reg, rm: Reg, ra: Reg, w: bool) {
        Arm64JIT::msub(self, rd, rn, rm, ra, w)
    }
    fn cmp(&mut self, rn: Reg, rm: Reg, w: bool) {
        Arm64JIT::cmp(self, rn, rm, w)
    }
    fn cset(&mut self, rd: Reg, cc: Cond, w: bool) {
        Arm64JIT::cset(self, rd, cc, w)
    }
    fn csel(&mut self, rd: Reg, rn: Reg, rm: Reg, cc: Cond, w: bool) {
        Arm64JIT::csel(self, rd, rn, rm, cc, w)
    }

    fn fadd(&mut self, rd: Reg, rn: Reg, rm: Reg, d: bool) {
        Arm64JIT::fadd(self, rd, rn, rm, d)
    }
    fn fsub(&mut self, rd: Reg, rn: Reg, rm: Reg, d: bool) {
        Arm64JIT::fsub(self, rd, rn, rm, d)
    }
    fn fmul(&mut self, rd: Reg, rn: Reg, rm: Reg, d: bool) {
        Arm64JIT::fmul(self, rd, rn, rm, d)
    }
    fn fdiv(&mut self, rd: Reg, rn: Reg, rm: Reg, d: bool) {
        Arm64JIT::fdiv(self, rd, rn, rm, d)
    }
    fn fmin(&mut self, rd: Reg, rn: Reg, rm: Reg, d: bool) {
        Arm64JIT::fmin(self, rd, rn, rm, d);
        self.canonicalize_nan(rd, d);
    }
    fn fmax(&mut self, rd: Reg, rn: Reg, rm: Reg, d: bool) {
        Arm64JIT::fmax(self, rd, rn, rm, d);
        self.canonicalize_nan(rd, d);
    }
    fn fsqrt(&mut self, rd: Reg, rn: Reg, d: bool) {
        Arm64JIT::fsqrt(self, rd, rn, d)
    }
    fn fabs(&mut self, rd: Reg, rn: Reg, d: bool) {
        Arm64JIT::fabs(self, rd, rn, d)
    }
    fn fneg(&mut self, rd: Reg, rn: Reg, d: bool) {
        Arm64JIT::fneg(self, rd, rn, d)
    }
    fn frintn(&mut self, rd: Reg, rn: Reg, d: bool) {
        Arm64JIT::frintn(self, rd, rn, d)
    }
    fn frintp(&mut self, rd: Reg, rn: Reg, d: bool) {
        Arm64JIT::frintp(self, rd, rn, d)
    }
    fn frintm(&mut self, rd: Reg, rn: Reg, d: bool) {
        Arm64JIT::frintm(self, rd, rn, d)
    }
    fn frintz(&mut self, rd: Reg, rn: Reg, d: bool) {
        Arm64JIT::frintz(self, rd, rn, d)
    }
    fn fcsel(&mut self, rd: Reg, rn: Reg, rm: Reg, cc: Cond, d: bool) {
        Arm64JIT::fcsel(self, rd, rn, rm, cc, d)
    }
    fn fcvtfi(&mut self, rd: Reg, rn: Reg, src_d: bool, dst_x: bool, unsigned: bool, sat: bool) {
        Arm64JIT::fcvtfi(self, rd, rn, src_d, dst_x, unsigned, sat)
    }
    fn scvtf(&mut self, rd: Reg, rn: Reg, src_x: bool, dst_d: bool, unsigned: bool) {
        Arm64JIT::scvtf(self, rd, rn, src_x, dst_d, unsigned)
    }
    fn fcvt_pd(&mut self, rd: Reg, rn: Reg, promote: bool) {
        Arm64JIT::fcvt_pd(self, rd, rn, promote)
    }
    fn fmov_dd(&mut self, rd: Reg, rn: Reg) {
        Arm64JIT::fmov_dd(self, rd, rn)
    }
    fn fmov_xf(&mut self, rd: Reg, rn: Reg, to_fp: bool, d: bool) {
        Arm64JIT::fmov_xf(self, rd, rn, to_fp, d)
    }
    fn fcmp_rel(&mut self, rd: Reg, ra: Reg, rb: Reg, rel: FRel, d: bool) {
        self.fcmp(ra, rb, d);
        self.cset(rd, fcond(rel), true);
    }
    fn b_fcmp_fix(&mut self, ra: Reg, rb: Reg, rel: FRel, d: bool) -> usize {
        self.fcmp(ra, rb, d);
        self.b_cond_fix(fcond(rel))
    }
    fn ldr_x(&mut self, rt: Reg, rn: Reg, off: u32) {
        Arm64JIT::ldr_x(self, rt, rn, off)
    }
    fn str_x(&mut self, rt: Reg, rn: Reg, off: u32) {
        Arm64JIT::str_x(self, rt, rn, off)
    }
    fn ldr_w(&mut self, rt: Reg, rn: Reg, off: u32) {
        Arm64JIT::ldr_w(self, rt, rn, off)
    }
    fn str_w(&mut self, rt: Reg, rn: Reg, off: u32) {
        Arm64JIT::str_w(self, rt, rn, off)
    }
    fn ldrb(&mut self, rt: Reg, rn: Reg, off: u32) {
        Arm64JIT::ldrb(self, rt, rn, off)
    }
    fn strb(&mut self, rt: Reg, rn: Reg, off: u32) {
        Arm64JIT::strb(self, rt, rn, off)
    }
    fn ldrh(&mut self, rt: Reg, rn: Reg, off: u32) {
        Arm64JIT::ldrh(self, rt, rn, off)
    }
    fn strh(&mut self, rt: Reg, rn: Reg, off: u32) {
        Arm64JIT::strh(self, rt, rn, off)
    }
    fn ldrsb_w(&mut self, rt: Reg, rn: Reg, off: u32) {
        Arm64JIT::ldrsb_w(self, rt, rn, off)
    }
    fn ldrsb_x(&mut self, rt: Reg, rn: Reg, off: u32) {
        Arm64JIT::ldrsb_x(self, rt, rn, off)
    }
    fn ldrsh_w(&mut self, rt: Reg, rn: Reg, off: u32) {
        Arm64JIT::ldrsh_w(self, rt, rn, off)
    }
    fn ldrsh_x(&mut self, rt: Reg, rn: Reg, off: u32) {
        Arm64JIT::ldrsh_x(self, rt, rn, off)
    }
    fn ldrsw(&mut self, rt: Reg, rn: Reg, off: u32) {
        Arm64JIT::ldrsw(self, rt, rn, off)
    }
    fn ldr_d(&mut self, rt: Reg, rn: Reg, off: u32) {
        Arm64JIT::ldr_d(self, rt, rn, off)
    }
    fn str_d(&mut self, rt: Reg, rn: Reg, off: u32) {
        Arm64JIT::str_d(self, rt, rn, off)
    }
    fn str_s(&mut self, rt: Reg, rn: Reg, off: u32) {
        Arm64JIT::str_s(self, rt, rn, off)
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

    /// call a helper by absolute address (address loaded into x16)
    fn call_helper(&mut self, addr: usize) {
        self.mov_imm(Reg::X16, addr as u64);
        self.blr(Reg::X16);
    }

    /// save x29/x30 + window regs (x19-x28, d8-d15); pin vm in x19, frame.base
    /// in x28. x30/lr MUST be saved: blr helper calls clobber it.
    fn prologue(&mut self, save_fp: bool) {
        self.stp_pre(Reg::X29, Reg::X30, Reg::SP, -16, false);
        self.mov(Reg::X29, Reg::SP);
        self.stp_pre(Self::VM, Reg::X20, Reg::SP, -16, false);
        self.stp_pre(Reg::X21, Reg::X22, Reg::SP, -16, false);
        self.stp_pre(Reg::X23, Reg::X24, Reg::SP, -16, false);
        self.stp_pre(Reg::X25, Reg::X26, Reg::SP, -16, false);
        self.stp_pre(Reg::X27, Self::FRAME_BASE, Reg::SP, -16, false);
        // d8-d15 are only touched when the function has float operands crossing
        // a block boundary; int-only functions skip the fp save (regs untouched)
        if save_fp {
            self.stp_pre(Reg::D8, Reg::D9, Reg::SP, -16, true);
            self.stp_pre(Reg::D10, Reg::D11, Reg::SP, -16, true);
            self.stp_pre(Reg::D12, Reg::D13, Reg::SP, -16, true);
            self.stp_pre(Reg::D14, Reg::D15, Reg::SP, -16, true);
        }
        self.mov(Self::VM, Self::arg(0));
        self.ldr_x(Self::FRAME_BASE, Self::VM, L::VM_CUR as u32);
        self.ldr_x(Self::FRAME_BASE, Self::FRAME_BASE, L::FRAME_BASE as u32);
    }

    fn epilogue(&mut self, save_fp: bool) {
        if save_fp {
            self.ldp_post(Reg::D14, Reg::D15, Reg::SP, 16, true);
            self.ldp_post(Reg::D12, Reg::D13, Reg::SP, 16, true);
            self.ldp_post(Reg::D10, Reg::D11, Reg::SP, 16, true);
            self.ldp_post(Reg::D8, Reg::D9, Reg::SP, 16, true);
        }
        self.ldp_post(Reg::X27, Self::FRAME_BASE, Reg::SP, 16, false);
        self.ldp_post(Reg::X25, Reg::X26, Reg::SP, 16, false);
        self.ldp_post(Reg::X23, Reg::X24, Reg::SP, 16, false);
        self.ldp_post(Reg::X21, Reg::X22, Reg::SP, 16, false);
        self.ldp_post(Self::VM, Reg::X20, Reg::SP, 16, false);
        self.ldp_post(Reg::X29, Reg::X30, Reg::SP, 16, false);
        self.ret();
    }
}

#[cfg(test)]
mod compile_tests {
    use crate::arch::arm64::Arm64JIT;

    /// compile the single defined func of a tiny wasm module with the arm64
    /// backend and dump the code (for llvm-mc disassembly)
    #[test]
    fn dump_compiled() {
        let Ok(wat) = std::env::var("ARM_DUMP_WAT") else {
            return; // set ARM_DUMP_WAT=<file.wat> to dump compiled code
        };
        let wasm = "/tmp/arm_dump.wasm";
        let out = std::process::Command::new("/opt/homebrew/bin/wat2wasm")
            .arg(&wat)
            .arg("-o")
            .arg(wasm)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let bytes = std::fs::read(wasm).unwrap();
        let m = crate::binary::decode(&bytes).unwrap();
        crate::validate::validate(&m).unwrap();
        let f = crate::bytecode::compile_func(&m, m.import_counts().0).unwrap();
        let be = Arm64JIT::new().unwrap();
        let c = crate::jit::compile_func(&be, &m, &f).unwrap();
        let entry = c.entry(0);
        // read enough words: scan until ret — just dump 4 KiB
        let mut code = Vec::new();
        unsafe {
            for i in 0..1024 {
                code.extend_from_slice(
                    &std::ptr::read_unaligned(entry.add(i * 4) as *const u32).to_le_bytes(),
                );
            }
        }
        std::fs::write("/tmp/arm64_func.bin", &code).unwrap();
    }
}
