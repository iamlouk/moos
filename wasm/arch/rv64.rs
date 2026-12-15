//! rv64 JIT emitter: register file + instruction encodings behind the shared
//! driver's [`JITBackend`] trait. rv64 has no flags register, so `cmp` records
//! the operands and the consumer (`cset`/`csel`/`b_cond_fix`) emits the fused
//! compare. Values of i32 width are kept sign-extended in regs (w-op results),
//! so unsigned compares shift/mask the low 32 bits.

use alloc::vec::Vec;

use crate::interp::layout as L;
use crate::jit::{AluOp, Cond, FRel, JITBackend, ShiftKind};
use crate::Error;

/// rv64 registers: X(n) = integer reg n, F(n) = FP reg n.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Reg {
    X(u8),
    F(u8),
}

impl Reg {
    fn x(self) -> u32 {
        match self {
            Reg::X(n) => n as u32,
            Reg::F(n) => n as u32,
        }
    }
}

const ZR: Reg = Reg::X(0);
const RA: Reg = Reg::X(1);
const SP: Reg = Reg::X(2);
/// emitter-internal temps (both callee-saved, saved in the prologue)
const T: Reg = Reg::X(26);
const SC: Reg = Reg::X(30); // SC alias for method bodies
const FSA: Reg = Reg::F(29); // FP_SCRATCH_A
const FSB: Reg = Reg::F(30); // FP_SCRATCH_B
const T2: Reg = Reg::X(27);

const OP: u32 = 0x33;
const OP_IMM: u32 = 0x13;
const OP32: u32 = 0x3B;
const OP_IMM32: u32 = 0x1B;
const LOAD: u32 = 0x03;
const STORE: u32 = 0x23;
const FP_LOAD: u32 = 0x07;
const FP_STORE: u32 = 0x27;
const FP_OP: u32 = 0x53;
const BRANCH: u32 = 0x63;
const JAL: u32 = 0x6F;
const JALR: u32 = 0x67;
const LUI: u32 = 0x37;
const SYSTEM: u32 = 0x73;

/// Canonical NaN bit patterns (spec constants; same as interp's).
const F32_CANONICAL_NAN: u32 = 0x7FC0_0000;
const F64_CANONICAL_NAN: u64 = 0x7FF8_0000_0000_0000;

pub struct Rv64JIT {
    buf: Vec<u8>,
    /// last `cmp` operands, consumed by cset/csel/b_cond_fix (no flags reg)
    cmp: Option<(Reg, Reg, bool)>,
}

impl Rv64JIT {
    pub fn new() -> Result<Rv64JIT, Error> {
        Ok(Rv64JIT {
            buf: Vec::new(),
            cmp: None,
        })
    }

    fn word(&mut self, w: u32) {
        self.buf.extend_from_slice(&w.to_le_bytes());
    }

    fn r_type(&mut self, f7: u32, rs2: Reg, rs1: Reg, f3: u32, rd: Reg, op: u32) {
        self.word((f7 << 25) | (rs2.x() << 20) | (rs1.x() << 15) | (f3 << 12) | (rd.x() << 7) | op);
    }

    fn i_type(&mut self, imm: i32, rs1: Reg, f3: u32, rd: Reg, op: u32) {
        assert!((-2048..2048).contains(&imm), "i-type imm out of range");
        self.word(((imm as u32) << 20) | (rs1.x() << 15) | (f3 << 12) | (rd.x() << 7) | op);
    }

    fn s_type(&mut self, imm: i32, rs2: Reg, rs1: Reg, f3: u32, op: u32) {
        assert!((-2048..2048).contains(&imm), "s-type imm out of range");
        let imm = imm as u32;
        self.word(
            ((imm >> 5) << 25)
                | (rs2.x() << 20)
                | (rs1.x() << 15)
                | (f3 << 12)
                | ((imm & 0x1F) << 7)
                | op,
        );
    }

    /// emit a branch with imm=0, return the word index for patch_fix
    fn b_fix_at(&mut self, rs2: Reg, rs1: Reg, f3: u32) -> usize {
        let at = self.buf.len() / 4;
        self.word((rs2.x() << 20) | (rs1.x() << 15) | (f3 << 12) | BRANCH);
        at
    }

    fn fp3(&mut self, f7: u32, rs2: Reg, rs1: Reg, f3: u32, rd: Reg) {
        self.word(
            (f7 << 25) | (rs2.x() << 20) | (rs1.x() << 15) | (f3 << 12) | (rd.x() << 7) | FP_OP,
        );
    }

    fn fp2(&mut self, f7: u32, rs1: Reg, f3: u32, rd: Reg) {
        self.word((f7 << 25) | (rs1.x() << 15) | (f3 << 12) | (rd.x() << 7) | FP_OP);
    }

    fn alu(&mut self, f7: u32, f3: u32, rd: Reg, rn: Reg, rm: Reg, w: bool) {
        self.r_type(f7, rm, rn, f3, rd, if w { OP32 } else { OP });
    }

    /// rd = cond(recorded cmp) as 0/1. i32 values are sign-extended in regs,
    /// so signed compares use the 64-bit slt/sub directly.
    fn cond_to(&mut self, cc: Cond, rd: Reg) {
        let (a, b, w) = self.cmp.take().expect("cmp before cond consumer");
        match cc {
            Cond::Eq => {
                self.r_type(0x20, b, a, 0, rd, OP); // sub
                self.i_type(1, rd, 3, rd, OP_IMM); // sltiu rd, rd, 1 (seqz)
            }
            Cond::Ne => {
                self.r_type(0x20, b, a, 0, rd, OP);
                self.r_type(0, rd, ZR, 3, rd, OP); // sltu rd, x0, rd (snez)
            }
            Cond::Lt | Cond::Gt | Cond::Le | Cond::Ge => {
                let (rs1, rs2, invert) = match cc {
                    Cond::Lt => (a, b, false),
                    Cond::Gt => (b, a, false),
                    Cond::Le => (b, a, true),
                    _ => (a, b, true),
                };
                self.r_type(0, rs2, rs1, 2, rd, OP); // slt
                if invert {
                    self.i_type(-1, rd, 4, rd, OP_IMM); // xori rd, rd, -1
                }
            }
            Cond::Lo | Cond::Hi | Cond::Ls | Cond::Hs => {
                // unsigned: comparing the high halves after slli x, 32 is
                // the same as comparing the zero-extended low 32 bits when w
                let (mut x, mut y) = (a, b);
                if w {
                    self.i_type(32, a, 1, T, OP_IMM); // slli t, a, 32
                    self.i_type(32, b, 1, T2, OP_IMM); // slli t2, b, 32
                    x = T;
                    y = T2;
                }
                let (rs1, rs2, invert) = match cc {
                    Cond::Lo => (x, y, false),
                    Cond::Hi => (y, x, false),
                    Cond::Ls => (y, x, true),
                    _ => (x, y, true),
                };
                self.r_type(0, rs2, rs1, 3, rd, OP); // sltu
                if invert {
                    self.i_type(-1, rd, 4, rd, OP_IMM);
                }
            }
            Cond::Mi => {
                self.r_type(0, ZR, a, 2, rd, OP); // slt rd, a, x0
            }
            Cond::Pl => {
                self.r_type(0, a, ZR, 2, rd, OP); // slt rd, x0, a
                self.i_type(-1, rd, 4, rd, OP_IMM);
            }
            Cond::Vs => self.i_type(0, ZR, 0, rd, OP_IMM), // never
            Cond::Vc => self.i_type(1, ZR, 0, rd, OP_IMM), // always
        }
    }

    /// emit a conditional branch (fixup) on the recorded cmp
    fn b_cond_taken(&mut self, cc: Cond) -> usize {
        let (a, b, w) = self.cmp.take().expect("cmp before cond consumer");
        let (mut a, mut b) = (a, b);
        if w && matches!(cc, Cond::Lo | Cond::Hi | Cond::Ls | Cond::Hs) {
            // unsigned 32-bit compare: comparing the high halves after
            // slli x, 32 is the same as comparing the zero-extended lows
            self.i_type(32, a, 1, T, OP_IMM); // slli t, a, 32
            self.i_type(32, b, 1, T2, OP_IMM); // slli t2, b, 32
            a = T;
            b = T2;
        }
        let (rs1, rs2, f3) = match cc {
            Cond::Eq => (a, b, 0),
            Cond::Ne => (a, b, 1),
            Cond::Lt => (a, b, 4),
            Cond::Ge => (a, b, 5),
            Cond::Gt => (b, a, 4), // b < a
            Cond::Le => (b, a, 5), // b >= a
            Cond::Lo => (a, b, 6),
            Cond::Hs => (a, b, 7),
            Cond::Hi => (b, a, 6),
            Cond::Ls => (b, a, 7),
            Cond::Mi => (a, ZR, 4),
            Cond::Pl => (a, ZR, 5),
            Cond::Vs => (ZR, ZR, 1), // bne x0, x0: never
            Cond::Vc => return self.jal_fix(),
        };
        self.b_fix_at(rs2, rs1, f3)
    }

    fn jal_fix(&mut self) -> usize {
        let at = self.buf.len() / 4;
        self.word(JAL); // jal x0, 0
        at
    }
}

impl JITBackend for Rv64JIT {
    type Reg = Reg;

    // logical roles -> physical regs (rv64 ABI: s0-s11/f s0-fs11 callee-saved;
    // a0-a5 = x10-x15 are the C ABI args)
    const VM: Reg = Reg::X(8); // s0
    const FRAME_BASE: Reg = Reg::X(9); // s1
    const FRAME_PTR: Reg = Reg::X(25); // s9: stack.ptr + frame_base*16
    const ZR: Reg = ZR;
    const RET0: Reg = Reg::X(10); // a0
    const SCRATCH_A: Reg = Reg::X(28); // t3
    const SCRATCH_B: Reg = Reg::X(29); // t4
    const SCRATCH_C: Reg = Reg::X(30); // t5
    const SCRATCH_D: Reg = Reg::X(31); // t6
    const INT_STAGE: Reg = Reg::X(6); // t1
    const MEM_ADDR: Reg = Reg::X(5); // t0
    const EA: Reg = Reg::X(7); // t2
    const HELPER: Reg = RA; // jalr ra, ra, 0
    const FP_STAGE: Reg = Reg::F(31); // ft11
    const FP_SCRATCH_A: Reg = Reg::F(29); // ft9
    const FP_SCRATCH_B: Reg = Reg::F(30); // ft10

    fn fresh(&self) -> Self {
        Rv64JIT {
            buf: Vec::new(),
            cmp: None,
        }
    }
    fn arg(i: usize) -> Reg {
        Reg::X((10 + i) as u8) // a0-a5
    }
    fn win_x(i: usize) -> Reg {
        Reg::X((18 + i) as u8) // s2-s9
    }
    fn win_d(i: usize) -> Reg {
        Reg::F(match i {
            0 => 8,
            1 => 9,
            _ => (16 + i) as u8,
        }) // fs0,fs1,fs2-fs9
    }
    fn int_win_idx(r: Reg) -> usize {
        (r.x() - 18) as usize
    }
    fn fp_win_idx(r: Reg) -> usize {
        match r.x() {
            8 => 0,
            9 => 1,
            n => (n - 16) as usize,
        }
    }

    fn pc(&self) -> usize {
        self.buf.len() / 4
    }
    fn take_code(&mut self) -> Vec<u8> {
        core::mem::take(&mut self.buf)
    }

    fn mov(&mut self, rd: Reg, rm: Reg) {
        self.i_type(0, rm, 0, rd, OP_IMM); // addi rd, rm, 0
    }
    fn mov_w(&mut self, rd: Reg, rm: Reg) {
        self.i_type(0, rm, 0, rd, OP_IMM32); // addiw: sign-extend low 32
    }
    fn mov_imm(&mut self, rd: Reg, v: u64) {
        if v as i64 == v as i32 as i64 {
            self.mov_imm_w(rd, v as u32);
            return;
        }
        self.mov_imm_w(rd, (v >> 32) as u32);
        self.i_type(32, rd, 1, rd, OP_IMM); // slli rd, rd, 32
        let lo = v as u32;
        if lo != 0 {
            self.mov_imm_w(T, lo);
            self.r_type(0x04, ZR, T, 0, T, OP32); // add.uw t, t, x0 (zext.w, Zba)
            self.r_type(0, T, rd, 0, rd, OP); // add rd, rd, t
        }
    }
    fn mov_imm_w(&mut self, rd: Reg, v: u32) {
        let s = v as i32;
        if (-2048..2048).contains(&s) {
            self.i_type(s, ZR, 0, rd, OP_IMM);
        } else {
            let hi = ((v as i64 + 0x800) >> 12) as u32 & 0xF_FFFF;
            self.word((hi << 12) | (rd.x() << 7) | LUI);
            self.i_type((s << 20) >> 20, rd, 0, rd, OP_IMM);
        }
    }
    fn add(&mut self, rd: Reg, rn: Reg, rm: Reg, w: bool) {
        self.alu(0, 0, rd, rn, rm, w)
    }
    fn sub(&mut self, rd: Reg, rn: Reg, rm: Reg, w: bool) {
        self.alu(0x20, 0, rd, rn, rm, w)
    }
    fn and(&mut self, rd: Reg, rn: Reg, rm: Reg, _w: bool) {
        self.alu(0, 7, rd, rn, rm, false)
    } // no andw; 64-bit on sign-extended is exact
    fn orr(&mut self, rd: Reg, rn: Reg, rm: Reg, _w: bool) {
        self.alu(0, 6, rd, rn, rm, false)
    } // no orw
    fn eor(&mut self, rd: Reg, rn: Reg, rm: Reg, _w: bool) {
        self.alu(0, 4, rd, rn, rm, false)
    } // no xorw
    fn mul(&mut self, rd: Reg, rn: Reg, rm: Reg, w: bool) {
        self.alu(1, 0, rd, rn, rm, w)
    }
    fn add_shifted(&mut self, rd: Reg, rn: Reg, rm: Reg, amount: u32, w: bool) {
        assert!(amount < 64);
        self.i_type(amount as i32, rm, 1, T, OP_IMM); // slli t, rm, amount
        self.alu(0, 0, rd, rn, T, w);
    }
    fn add_imm(&mut self, rd: Reg, rn: Reg, imm: u32, w: bool) {
        self.i_type(imm as i32, rn, 0, rd, if w { OP_IMM32 } else { OP_IMM });
    }
    fn alu_imm(&mut self, op: AluOp, rd: Reg, rn: Reg, imm: u64, w: bool) {
        let fits = (-2048..2048).contains(&(imm as i64));
        match op {
            AluOp::Add => {
                if fits {
                    self.i_type(
                        imm as i64 as i32,
                        rn,
                        0,
                        rd,
                        if w { OP_IMM32 } else { OP_IMM },
                    );
                } else {
                    // T2: mov_imm uses T as its own scratch, so rd==T would alias
                    self.mov_imm(T2, imm);
                    self.alu(0, 0, rd, rn, T2, w);
                }
            }
            AluOp::Sub => {
                let n = imm.wrapping_neg();
                if (-2048..2048).contains(&(n as i64)) {
                    self.i_type(
                        n as i64 as i32,
                        rn,
                        0,
                        rd,
                        if w { OP_IMM32 } else { OP_IMM },
                    );
                } else {
                    self.mov_imm(T2, n);
                    self.alu(0x20, 0, rd, rn, T2, w);
                }
            }
            // and/or/eor are 64-bit on sign-extended i32 values (exact for the
            // low 32 bits); the imm forms sign-extend imm12 the same way
            AluOp::And | AluOp::Or | AluOp::Xor => {
                let f3 = match op {
                    AluOp::And => 7,
                    AluOp::Or => 6,
                    _ => 4,
                };
                if fits {
                    self.i_type(imm as i64 as i32, rn, f3, rd, OP_IMM);
                } else {
                    self.mov_imm(T2, imm);
                    self.alu(0, f3, rd, rn, T2, false);
                }
            }
        }
    }
    fn cmp_imm(&mut self, rn: Reg, imm: u64, w: bool) {
        // SCRATCH_D is never touched by the cond_to/csel consumers
        if w {
            // sign-extended u32: 64-bit signed cmp == i32 signed cmp, and the
            // unsigned-w path in cond_to masks both operands to 32 bits
            self.mov_imm_w(Self::SCRATCH_D, imm as u32);
        } else {
            self.mov_imm(Self::SCRATCH_D, imm);
        }
        self.cmp = Some((rn, Self::SCRATCH_D, w));
    }
    fn shift_imm(&mut self, kind: ShiftKind, rd: Reg, rn: Reg, amount: u32, w: bool) {
        let sh = amount & if w { 31 } else { 63 };
        let (f7, f3) = match kind {
            ShiftKind::Lsl => (0, 1),
            ShiftKind::Lsr => (0, 5),
            ShiftKind::Asr => (0x20, 5),
            ShiftKind::Ror => (0x30, 5), // Zbb rori/roriw
        };
        self.i_type(
            ((f7 << 5) | sh) as i32,
            rn,
            f3,
            rd,
            if w { OP_IMM32 } else { OP_IMM },
        );
    }
    fn neg(&mut self, rd: Reg, rm: Reg, w: bool) {
        self.r_type(0x20, rm, ZR, 0, rd, if w { OP32 } else { OP }); // sub rd, x0, rm
    }
    fn shift_var(&mut self, kind: ShiftKind, rd: Reg, rn: Reg, rm: Reg, w: bool) {
        let (f7, f3) = match kind {
            ShiftKind::Lsl => (0, 1),
            ShiftKind::Lsr => (0, 5),
            ShiftKind::Asr => (0x20, 5),
            ShiftKind::Ror => (0x30, 5), // Zbb ror/rorw
        };
        self.r_type(f7, rm, rn, f3, rd, if w { OP32 } else { OP });
    }
    fn lsr_imm(&mut self, rd: Reg, rn: Reg, imm: u32, w: bool) {
        assert!(imm < if w { 32 } else { 64 });
        self.i_type(imm as i32, rn, 5, rd, if w { OP_IMM32 } else { OP_IMM }); // srli
    }
    fn sxtb(&mut self, rd: Reg, rn: Reg, _w: bool) {
        self.word(0x6040_1013 | (rn.x() << 15) | (rd.x() << 7)); // Zbb sext.b
    }
    fn sxth(&mut self, rd: Reg, rn: Reg, _w: bool) {
        self.word(0x6050_1013 | (rn.x() << 15) | (rd.x() << 7)); // Zbb sext.h
    }
    fn sxtw(&mut self, rd: Reg, rn: Reg) {
        self.i_type(0, rn, 0, rd, OP_IMM32); // addiw rd, rn, 0
    }
    fn clz(&mut self, rd: Reg, rn: Reg, w: bool) {
        self.word(0x6000_1013 | (rn.x() << 15) | (rd.x() << 7) | if w { OP_IMM32 } else { OP_IMM });
    }
    fn ctz(&mut self, rd: Reg, rn: Reg, w: bool) {
        self.word(0x6010_1013 | (rn.x() << 15) | (rd.x() << 7) | if w { OP_IMM32 } else { OP_IMM });
    }
    fn popcnt(&mut self, rd: Reg, rn: Reg, w: bool) {
        self.word(0x6020_1013 | (rn.x() << 15) | (rd.x() << 7) | if w { OP_IMM32 } else { OP_IMM });
        // Zbb cpop
    }
    fn sdiv(&mut self, rd: Reg, rn: Reg, rm: Reg, w: bool) {
        self.alu(1, 4, rd, rn, rm, w)
    }
    fn udiv(&mut self, rd: Reg, rn: Reg, rm: Reg, w: bool) {
        self.alu(1, 5, rd, rn, rm, w)
    }
    fn msub(&mut self, rd: Reg, rn: Reg, rm: Reg, ra: Reg, w: bool) {
        // rd = ra - rn*rm = rem(ra, rn)
        let _ = rm;
        self.r_type(1, rn, ra, 6, rd, if w { OP32 } else { OP }); // rem/remw
    }
    fn cmp(&mut self, rn: Reg, rm: Reg, w: bool) {
        self.cmp = Some((rn, rm, w));
    }
    fn cset(&mut self, rd: Reg, cc: Cond, _w: bool) {
        self.cond_to(cc, rd);
    }
    fn csel(&mut self, rd: Reg, rn: Reg, rm: Reg, cc: Cond, _w: bool) {
        self.cond_to(cc, T2); // t2 = cond
        self.r_type(0x20, T2, ZR, 0, T2, OP); // neg t2, t2 (mask)
        self.r_type(0, T2, rn, 7, rd, OP); // and rd, rn, t2
        self.i_type(-1, T2, 4, T2, OP_IMM); // xori t2, t2, -1 (~mask)
        self.r_type(0, T2, rm, 7, T, OP); // and t, rm, ~mask
        self.r_type(0, T, rd, 6, rd, OP); // or rd, rd, t
    }

    fn fadd(&mut self, rd: Reg, rn: Reg, rm: Reg, d: bool) {
        self.fp3(if d { 1 } else { 0 }, rm, rn, 0, rd)
    }
    fn fsub(&mut self, rd: Reg, rn: Reg, rm: Reg, d: bool) {
        self.fp3(if d { 5 } else { 4 }, rm, rn, 0, rd)
    }
    fn fmul(&mut self, rd: Reg, rn: Reg, rm: Reg, d: bool) {
        self.fp3(if d { 9 } else { 8 }, rm, rn, 0, rd)
    }
    fn fdiv(&mut self, rd: Reg, rn: Reg, rm: Reg, d: bool) {
        self.fp3(if d { 0xD } else { 0xC }, rm, rn, 0, rd)
    }
    fn fmin(&mut self, rd: Reg, rn: Reg, rm: Reg, d: bool) {
        self.fminmax(rd, rn, rm, 0, d)
    }
    fn fmax(&mut self, rd: Reg, rn: Reg, rm: Reg, d: bool) {
        self.fminmax(rd, rn, rm, 1, d)
    }
    fn fsqrt(&mut self, rd: Reg, rn: Reg, d: bool) {
        self.fp2(if d { 0x2D } else { 0x2C }, rn, 0, rd)
    }
    fn fabs(&mut self, rd: Reg, rn: Reg, d: bool) {
        self.fp3(if d { 0x11 } else { 0x10 }, rn, rn, 0, rd)
    } // fsgnj
    fn fneg(&mut self, rd: Reg, rn: Reg, d: bool) {
        self.fp3(if d { 0x11 } else { 0x10 }, rn, rn, 1, rd)
    } // fsgnjn
    fn frintn(&mut self, rd: Reg, rn: Reg, d: bool) {
        self.frint(rd, rn, 0, d)
    } // RNE
    fn frintp(&mut self, rd: Reg, rn: Reg, d: bool) {
        self.frint(rd, rn, 3, d)
    } // RUP
    fn frintm(&mut self, rd: Reg, rn: Reg, d: bool) {
        self.frint(rd, rn, 2, d)
    } // RDN
    fn frintz(&mut self, rd: Reg, rn: Reg, d: bool) {
        self.frint(rd, rn, 1, d)
    } // RTZ
    fn fcsel(&mut self, rd: Reg, rn: Reg, rm: Reg, cc: Cond, d: bool) {
        // int cmp recorded; select float bits branchlessly
        self.cond_to(cc, T2);
        self.r_type(0x20, T2, ZR, 0, T2, OP); // mask = -cond
        let mvx = if d { 0x71 } else { 0x70 }; // fmv.x.d / fmv.x.w
        let mvr = if d { 0x79 } else { 0x78 }; // fmv.d.x / fmv.w.x
        self.fp2(mvx, rn, 0, T);
        self.fp2(mvx, rm, 0, SC);
        self.r_type(0, T2, T, 7, T, OP); // t &= mask
        self.i_type(-1, T2, 4, T2, OP_IMM); // ~mask
        self.r_type(0, T2, SC, 7, SC, OP); // sc &= ~mask
        self.r_type(0, SC, T, 6, T, OP); // t |= sc
        self.fp2(mvr, T, 0, rd);
    }
    fn fcvtfi(&mut self, rd: Reg, rn: Reg, src_d: bool, dst_x: bool, unsigned: bool, sat: bool) {
        if !sat {
            // fcvt uses the dynamic frm; trapping trunc must round toward zero
            self.word(0x0020_5073 | (1 << 15)); // fsrmi 1 (RTZ)
            let f7 = if src_d { 0x61 } else { 0x60 };
            let rs2 = match (dst_x, unsigned) {
                (false, false) => 0,
                (false, true) => 1,
                (true, false) => 2,
                (true, true) => 3,
            };
            self.fp3(f7, Reg::X(rs2 as u8), rn, 7, rd); // f3=7: dynamic frm
            self.word(0x0020_5073); // fsrmi 0 (restore RNE)
        } else {
            self.trunc_sat(rd, rn, src_d, dst_x, unsigned);
        }
    }
    fn scvtf(&mut self, rd: Reg, rn: Reg, src_x: bool, dst_d: bool, unsigned: bool) {
        let f7 = if dst_d { 0x69 } else { 0x68 };
        let rs2 = match (src_x, unsigned) {
            (false, false) => 0,
            (false, true) => 1,
            (true, false) => 2,
            (true, true) => 3,
        };
        self.fp3(f7, Reg::X(rs2 as u8), rn, 0, rd);
    }
    fn fcvt_pd(&mut self, rd: Reg, rn: Reg, promote: bool) {
        // promote = fcvt.d.s (f7 0x21, rs2 0); demote = fcvt.s.d (f7 0x20, rs2 1)
        self.fp3(
            if promote { 0x21 } else { 0x20 },
            Reg::X(if promote { 0 } else { 1 }),
            rn,
            0,
            rd,
        );
    }
    fn fmov_dd(&mut self, rd: Reg, rn: Reg) {
        self.fp3(0x11, rn, rn, 0, rd); // fmv.d = fsgnj.d with rs2 == rs1
    }
    fn fmov_xf(&mut self, rd: Reg, rn: Reg, to_fp: bool, d: bool) {
        let f7 = match (to_fp, d) {
            (true, false) => 0x78,  // fmv.w.x
            (true, true) => 0x79,   // fmv.d.x
            (false, false) => 0x70, // fmv.x.w
            (false, true) => 0x71,  // fmv.x.d
        };
        self.fp2(f7, rn, 0, rd);
    }
    fn fcmp_rel(&mut self, rd: Reg, ra: Reg, rb: Reg, rel: FRel, d: bool) {
        let f7 = if d { 0x51 } else { 0x50 };
        match rel {
            FRel::Eq => self.fp3(f7, rb, ra, 2, rd), // feq
            FRel::Ne => {
                self.fp3(f7, rb, ra, 2, rd);
                self.i_type(-1, rd, 4, rd, OP_IMM); // xori rd, rd, -1
            }
            FRel::Lt => self.fp3(f7, rb, ra, 1, rd), // flt
            FRel::Gt => self.fp3(f7, ra, rb, 1, rd), // flt rb, ra
            FRel::Le => self.fp3(f7, rb, ra, 0, rd), // fle
            FRel::Ge => self.fp3(f7, ra, rb, 0, rd), // fle rb, ra
            FRel::Nan => unreachable!("use b_fcmp_fix"),
        }
    }
    fn b_fcmp_fix(&mut self, ra: Reg, rb: Reg, rel: FRel, d: bool) -> usize {
        let f7 = if d { 0x51 } else { 0x50 };
        // compute rel into T, branch if nonzero (or zero for Nan)
        match rel {
            FRel::Eq => {
                self.fp3(f7, rb, ra, 2, T);
                self.b_fix_at(ZR, T, 1)
            } // bne t, x0
            FRel::Ne => {
                self.fp3(f7, rb, ra, 2, T);
                self.b_fix_at(ZR, T, 0)
            } // beq t, x0
            FRel::Lt => {
                self.fp3(f7, rb, ra, 1, T);
                self.b_fix_at(ZR, T, 1)
            }
            FRel::Gt => {
                self.fp3(f7, ra, rb, 1, T);
                self.b_fix_at(ZR, T, 1)
            }
            FRel::Le => {
                self.fp3(f7, rb, ra, 0, T);
                self.b_fix_at(ZR, T, 1)
            }
            FRel::Ge => {
                self.fp3(f7, ra, rb, 0, T);
                self.b_fix_at(ZR, T, 1)
            }
            FRel::Nan => {
                self.fp3(f7, ra, ra, 2, T);
                self.b_fix_at(ZR, T, 0)
            } // beq t, x0 (t=0 iff NaN)
        }
    }

    fn ldr_x(&mut self, rt: Reg, rn: Reg, off: u32) {
        self.i_type(off as i32, rn, 3, rt, LOAD)
    }
    fn str_x(&mut self, rt: Reg, rn: Reg, off: u32) {
        self.s_type(off as i32, rt, rn, 3, STORE)
    }
    fn ldr_w(&mut self, rt: Reg, rn: Reg, off: u32) {
        self.i_type(off as i32, rn, 2, rt, LOAD)
    }
    fn str_w(&mut self, rt: Reg, rn: Reg, off: u32) {
        self.s_type(off as i32, rt, rn, 2, STORE)
    }
    fn ldrb(&mut self, rt: Reg, rn: Reg, off: u32) {
        self.i_type(off as i32, rn, 0, rt, LOAD)
    }
    fn strb(&mut self, rt: Reg, rn: Reg, off: u32) {
        self.s_type(off as i32, rt, rn, 0, STORE)
    }
    fn ldrh(&mut self, rt: Reg, rn: Reg, off: u32) {
        self.i_type(off as i32, rn, 1, rt, LOAD)
    }
    fn strh(&mut self, rt: Reg, rn: Reg, off: u32) {
        self.s_type(off as i32, rt, rn, 1, STORE)
    }
    fn ldrsb_w(&mut self, rt: Reg, rn: Reg, off: u32) {
        self.ldrb(rt, rn, off)
    }
    fn ldrsb_x(&mut self, rt: Reg, rn: Reg, off: u32) {
        self.ldrb(rt, rn, off)
    }
    fn ldrsh_w(&mut self, rt: Reg, rn: Reg, off: u32) {
        self.ldrh(rt, rn, off)
    }
    fn ldrsh_x(&mut self, rt: Reg, rn: Reg, off: u32) {
        self.ldrh(rt, rn, off)
    }
    fn ldrsw(&mut self, rt: Reg, rn: Reg, off: u32) {
        self.ldr_w(rt, rn, off)
    }
    fn ldr_d(&mut self, rt: Reg, rn: Reg, off: u32) {
        self.i_type(off as i32, rn, 3, rt, FP_LOAD)
    }
    fn str_d(&mut self, rt: Reg, rn: Reg, off: u32) {
        self.s_type(off as i32, rt, rn, 3, FP_STORE)
    }
    fn str_s(&mut self, rt: Reg, rn: Reg, off: u32) {
        self.s_type(off as i32, rt, rn, 2, FP_STORE)
    }

    fn b_fix(&mut self) -> usize {
        self.jal_fix() // jal x0
    }
    fn b_cond_fix(&mut self, cc: Cond) -> usize {
        self.b_cond_taken(cc)
    }
    fn cb_fix(&mut self, rt: Reg, nz: bool, _w: bool) -> usize {
        // w values are sign-extended, so 64-bit beq/bne against x0 is exact
        self.b_fix_at(ZR, rt, if nz { 1 } else { 0 })
    }
    fn patch_fix(&mut self, at: usize, target: usize) {
        let off = (target as i64 - at as i64) * 4;
        let w = u32::from_le_bytes(self.buf[at * 4..at * 4 + 4].try_into().unwrap());
        let nw = if w & 0x7F == JAL {
            assert!(
                off.abs() < (1 << 20) && off % 4 == 0,
                "jal target out of range"
            );
            let imm = off as u32;
            let enc = (((imm >> 20) & 1) << 31)
                | (((imm >> 1) & 0x3FF) << 21)
                | (((imm >> 11) & 1) << 20)
                | (((imm >> 12) & 0xFF) << 12);
            (w & 0xFFF) | enc
        } else {
            // conditional branch: ±4 KiB (asserted; targets are within one function)
            assert!(
                off.abs() < 4096 && off % 2 == 0,
                "cond branch out of ±4KiB range"
            );
            let imm = off as u32;
            let enc = (((imm >> 12) & 1) << 31)
                | (((imm >> 5) & 0x3F) << 25)
                | (((imm >> 1) & 0xF) << 8)
                | (((imm >> 11) & 1) << 7);
            (w & 0x01FF_F07F) | enc
        };
        self.buf[at * 4..at * 4 + 4].copy_from_slice(&nw.to_le_bytes());
    }

    fn call_helper(&mut self, addr: usize) {
        self.mov_imm(RA, addr as u64);
        self.i_type(0, RA, 0, RA, JALR); // jalr ra, ra, 0
    }

    /// save ra + s0-s11 (+ fs0-fs11 when save_fp); pin vm in s0, frame.base in s1
    fn prologue(&mut self, save_fp: bool) {
        let frame: i32 = if save_fp { 208 } else { 112 };
        self.i_type(-frame, SP, 0, SP, OP_IMM); // addi sp, sp, -frame
        self.s_type(0, RA, SP, 3, STORE); // sd ra, 0(sp)
        for (i, r) in [8u8, 9, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27]
            .iter()
            .enumerate()
        {
            self.s_type(8 + i as i32 * 8, Reg::X(*r), SP, 3, STORE);
        }
        if save_fp {
            for (i, r) in [8u8, 9, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27]
                .iter()
                .enumerate()
            {
                self.s_type(104 + i as i32 * 8, Reg::F(*r), SP, 3, FP_STORE);
            }
        }
        self.mov(Self::VM, Self::arg(0)); // mv s0, a0
        self.i_type(L::VM_CUR as i32, Self::VM, 3, Self::FRAME_BASE, LOAD);
        self.i_type(
            L::FRAME_BASE as i32,
            Self::FRAME_BASE,
            3,
            Self::FRAME_BASE,
            LOAD,
        );
    }

    fn epilogue(&mut self, save_fp: bool) {
        let frame: i32 = if save_fp { 208 } else { 112 };
        // same slot mapping as the prologue saves
        if save_fp {
            for (i, r) in [8u8, 9, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27]
                .iter()
                .enumerate()
            {
                self.i_type(104 + i as i32 * 8, SP, 3, Reg::F(*r), FP_LOAD);
            }
        }
        for (i, r) in [8u8, 9, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27]
            .iter()
            .enumerate()
        {
            self.i_type(8 + i as i32 * 8, SP, 3, Reg::X(*r), LOAD);
        }
        self.i_type(0, SP, 3, RA, LOAD); // ld ra, 0(sp)
        self.i_type(frame, SP, 0, SP, OP_IMM); // addi sp, sp, frame
        self.i_type(0, RA, 0, ZR, JALR); // jalr x0, ra, 0 (ret)
    }
}

impl Rv64JIT {
    /// wasm min/max: native fmin/fmax return the non-NaN operand, so select
    /// the canonical NaN whenever either input is NaN
    fn fminmax(&mut self, rd: Reg, rn: Reg, rm: Reg, f3: u32, d: bool) {
        // NaN check first: rd may alias rn, so don't inspect rn after fmin
        let f7 = if d { 0x51 } else { 0x50 };
        self.fp3(f7, rn, rn, 2, T); // feq t, rn, rn
        self.fp3(f7, rm, rm, 2, T2); // feq t2, rm, rm
        self.r_type(0, T2, T, 7, T, OP); // t = 1 iff neither input is NaN
        self.fp3(if d { 0x15 } else { 0x14 }, rm, rn, f3, rd);
        self.r_type(0x20, T, ZR, 0, T, OP); // mask = -t (all ones iff no NaN)
        let mvx = if d { 0x71 } else { 0x70 }; // fmv.x.d / fmv.x.w
        let mvr = if d { 0x79 } else { 0x78 }; // fmv.d.x / fmv.w.x
        self.fp2(mvx, rd, 0, SC);
        self.r_type(0, T, SC, 7, SC, OP); // sc = fmin bits iff no NaN input
        let bits = if d {
            F64_CANONICAL_NAN
        } else {
            F32_CANONICAL_NAN as u64
        };
        self.mov_imm(T2, bits);
        self.i_type(-1, T, 4, T, OP_IMM); // t = ~mask (all ones iff NaN input)
        self.r_type(0, T, T2, 7, T2, OP); // t2 = canon bits iff NaN input
        self.r_type(0, T2, SC, 6, SC, OP); // or
        self.fp2(mvr, SC, 0, rd);
    }

    /// wasm frint via frm + fcvt round-trip; out-of-range/NaN -> rd = rn
    fn frint(&mut self, rd: Reg, rn: Reg, mode: u32, d: bool) {
        let f7 = if d { 0x51 } else { 0x50 };
        let mvr = if d { 0x79 } else { 0x78 }; // fmv.d.x / fmv.w.x
        let hi = if d {
            0x43E0_0000_0000_0000u64
        } else {
            0x5F80_0000
        }; // 2^63 / 2^31
        let lo = if d {
            0xC3E0_0000_0000_0000u64
        } else {
            0xDF80_0000
        }; // -2^63 / -2^31
        self.mov_imm(T, hi);
        self.fp2(mvr, T, 0, FSA);
        self.fp3(f7, FSA, rn, 1, T2); // flt t2, rn, hi
        let skip1 = self.b_fix_at(ZR, T2, 0); // beq t2, x0, done (x >= hi or NaN)
        self.mov_imm(T, lo);
        self.fp2(mvr, T, 0, FSA);
        self.fp3(f7, FSA, rn, 1, T2); // flt t2, rn, lo
        let skip2 = self.b_fix_at(ZR, T2, 1); // bne t2, x0, done (x < lo)
        self.word(0x0020_5073 | (mode << 15)); // fsrmi mode
        let cw = if d { 2 } else { 0 }; // fcvt.l / fcvt.w
        self.fp3(if d { 0x61 } else { 0x60 }, Reg::X(cw), rn, 7, T); // f3=7 dyn
        self.fp3(if d { 0x69 } else { 0x68 }, Reg::X(cw), T, 0, rd); // int->float exact
        self.word(0x0020_5073); // fsrmi 0 (restore RNE)
        let done = self.pc();
        self.patch_fix(skip1, done);
        self.patch_fix(skip2, done);
    }

    /// trunc_sat (input already frintz'd): NaN->0, clamp to dst range
    fn trunc_sat(&mut self, rd: Reg, rn: Reg, src_d: bool, dst_x: bool, unsigned: bool) {
        let f7 = if src_d { 0x51 } else { 0x50 };
        let mvx = if src_d { 0x71 } else { 0x70 }; // fmv.x.d / fmv.x.w
        let mvr = if src_d { 0x79 } else { 0x78 }; // fmv.d.x / fmv.w.x
                                                   // fa = (rn == rn) ? rn : 0
        self.fp3(f7, rn, rn, 2, T2); // feq t2, rn, rn
        self.r_type(0x20, T2, ZR, 0, T2, OP); // mask = -t2
        self.fp2(mvx, rn, 0, T);
        self.r_type(0, T2, T, 7, T, OP); // t &= mask
        self.fp2(mvr, T, 0, FSA); // fa = nan ? 0 : rn
                                  // hi edge: x >= 2^w -> MAX
        let w = if dst_x { 64u32 } else { 32 };
        let hi = if src_d {
            match w {
                64 => 0x43E0_0000_0000_0000u64,
                _ => 0x41E0_0000_0000_0000,
            }
        } else {
            match w {
                64 => 0x5F80_0000u64,
                _ => 0x4F00_0000,
            }
        };
        self.mov_imm(T, hi);
        self.fp2(mvr, T, 0, FSB);
        self.fp3(f7, FSA, FSB, 0, T2); // fle t2, FSB, FSA = hi <= fa
        let hi_fix = self.b_fix_at(ZR, T2, 1); // bne t2, x0, max_path
                                               // low clamp: fa = fmax(fa, lo); unsigned lo = 0
        let lo = if unsigned {
            0u64
        } else if src_d {
            match w {
                64 => 0xC3E0_0000_0000_0000u64,
                _ => 0xC1E0_0000_0000_0000,
            }
        } else {
            match w {
                64 => 0xDF80_0000u64,
                _ => 0xCF00_0000,
            }
        };
        self.mov_imm(T, lo);
        self.fp2(mvr, T, 0, FSB);
        self.fp3(if src_d { 0x15 } else { 0x14 }, FSB, FSA, 1, FSA); // fmax
        let cw = match (dst_x, unsigned) {
            (false, false) => 0,
            (false, true) => 1,
            (true, false) => 2,
            (true, true) => 3,
        };
        self.fp3(if src_d { 0x61 } else { 0x60 }, Reg::X(cw), FSA, 7, rd); // f3=7 dyn
        let done = self.jal_fix();
        let max_at = self.pc();
        self.patch_fix(hi_fix, max_at);
        let max_v = if unsigned {
            if dst_x {
                u64::MAX
            } else {
                u32::MAX as u64
            }
        } else if dst_x {
            -1i64 as u64 // i64::MAX
        } else {
            i32::MAX as u64
        };
        self.mov_imm(rd, max_v);
        let end = self.pc();
        self.patch_fix(done, end);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jit::{Cond, FRel, JITBackend, ShiftKind};

    /// emit one of each instruction and dump the words for llvm-objdump
    #[test]
    fn dump_encodings() {
        let mut e = Rv64JIT::new().unwrap();
        let a = Reg::X(10);
        let b = Reg::X(11);
        let c = Reg::X(12);
        e.mov_imm(a, 0x8022abbe);
        e.mov_imm_w(b, 0x12345678);
        e.mov(a, b);
        e.mov_w(a, b);
        e.add(a, b, c, false);
        e.add(a, b, c, true);
        e.sub(a, b, c, false);
        e.and(a, b, c, true);
        e.orr(a, b, c, false);
        e.eor(a, b, c, true);
        e.mul(a, b, c, false);
        e.add_shifted(a, b, c, 4, false);
        e.add_imm(a, b, 8, false);
        e.alu_imm(crate::jit::AluOp::Add, a, b, 100, false);
        e.alu_imm(crate::jit::AluOp::Add, a, b, 100, true);
        e.alu_imm(crate::jit::AluOp::Sub, a, b, 0x8000_0000, true);
        e.alu_imm(crate::jit::AluOp::And, a, b, 0xF0F0_F0F0, false);
        e.alu_imm(crate::jit::AluOp::Or, a, b, 0x1234, true);
        e.alu_imm(crate::jit::AluOp::Xor, a, b, -1i64 as u64, false);
        e.cmp_imm(b, 42, true);
        e.cset(a, Cond::Lt, true);
        e.cmp_imm(b, 0x1_0000_0000, false);
        e.cset(a, Cond::Lo, false);
        e.shift_imm(ShiftKind::Lsl, a, b, 3, true);
        e.shift_imm(ShiftKind::Asr, a, b, 7, false);
        e.shift_imm(ShiftKind::Lsr, a, b, 33, false);
        e.shift_imm(ShiftKind::Ror, a, b, 5, true);
        e.neg(a, b, true);
        e.shift_var(ShiftKind::Lsl, a, b, c, false);
        e.shift_var(ShiftKind::Asr, a, b, c, true);
        e.shift_var(ShiftKind::Lsr, a, b, c, false);
        e.shift_var(ShiftKind::Ror, a, b, c, true);
        e.lsr_imm(a, b, 16, false);
        e.sxtb(a, b, true);
        e.sxth(a, b, false);
        e.sxtw(a, b);
        e.clz(a, b, false);
        e.ctz(a, b, true);
        e.sdiv(a, b, c, false);
        e.udiv(a, b, c, true);
        e.msub(a, b, c, Reg::X(13), false);
        e.cmp(b, c, false);
        e.cset(a, Cond::Eq, false);
        e.cmp(b, c, true);
        e.cset(a, Cond::Lo, true);
        e.cmp(b, c, false);
        e.csel(a, b, c, Cond::Ne, false);
        let f1 = Reg::F(8);
        let f2 = Reg::F(9);
        let f3 = Reg::F(10);
        e.fadd(f1, f2, f3, false);
        e.fadd(f1, f2, f3, true);
        e.fsub(f1, f2, f3, true);
        e.fmul(f1, f2, f3, false);
        e.fdiv(f1, f2, f3, true);
        e.fmin(f1, f2, f3, false);
        e.fmax(f1, f2, f3, true);
        e.fsqrt(f1, f2, false);
        e.fabs(f1, f2, true);
        e.fneg(f1, f2, false);
        e.frintz(f1, f2, true);
        e.frintn(f1, f2, false);
        e.fcmp_rel(a, f1, f2, FRel::Lt, true);
        e.fcmp_rel(a, f1, f2, FRel::Ge, false);
        e.fcvtfi(a, f1, true, true, false, false);
        e.fcvtfi(a, f1, false, false, true, false);
        e.fcvtfi(a, f1, true, false, true, true);
        e.scvtf(f1, a, true, true, false);
        e.fcvt_pd(f1, f2, true);
        e.fmov_dd(f1, f2);
        e.fmov_xf(a, f1, false, true);
        e.fmov_xf(f1, a, true, false);
        e.ldr_x(a, b, 8);
        e.str_x(a, b, 16);
        e.ldr_w(a, b, 4);
        e.str_w(a, b, 4);
        e.ldrb(a, b, 0);
        e.strb(a, b, 0);
        e.ldrh(a, b, 2);
        e.strh(a, b, 2);
        e.ldrsw(a, b, 4);
        e.ldr_d(f1, b, 8);
        e.str_d(f1, b, 8);
        e.str_s(f1, b, 4);
        e.cmp(b, c, false);
        let f = e.b_cond_fix(Cond::Hi);
        e.cb_fix(a, true, false);
        let j = e.b_fix();
        e.patch_fix(f, j + 8);
        e.patch_fix(j, f + 16);
        e.call_helper(0x8022abbe);
        e.prologue(true);
        e.epilogue(true);
        std::fs::write("/tmp/rv64_dump.bin", &e.buf).unwrap();
    }
}

#[cfg(test)]
mod compile_tests {
    use crate::arch::rv64::Rv64JIT;

    /// compile the single defined func of a tiny wasm module with the rv64
    /// backend and dump the code (for llvm-mc disassembly)
    #[test]
    fn dump_compiled() {
        let Ok(wat) = std::env::var("RV_DUMP_WAT") else {
            return; // set RV_DUMP_WAT=<file.wat> to dump compiled code
        };
        let wasm = "/tmp/rv_dump.wasm";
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
        let be = Rv64JIT::new().unwrap();
        let c = crate::jit::compile_func(&be, &m, &f).unwrap();
        let entry = c.entry(0);
        // read enough words: scan until ret (jalr x0, ra) — just dump 4 KiB
        let mut code = Vec::new();
        unsafe {
            for i in 0..1024 {
                code.extend_from_slice(
                    &std::ptr::read_unaligned(entry.add(i * 4) as *const u32).to_le_bytes(),
                );
            }
        }
        std::fs::write("/tmp/rv64_func.bin", &code).unwrap();
    }
}
