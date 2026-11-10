//! Compilation of validated function bodies to a flat `Vec<Instr>` — one big
//! enum with grouped payloads for instruction families. Execution (interp.rs)
//! and the JIT (jit.rs) both lower from this bytecode.
//!
//! Branch labels are resolved to program counters at compile time; the
//! block/loop/if/else/end structure itself needs no runtime state because the
//! validator already fixed the operand-stack shape at every branch target.

use alloc::vec::Vec;

use crate::binary::{BlockType, Module, Op, RefType, ValType};
use crate::Error;

/// One compiled instruction.
#[derive(Clone, Debug, PartialEq)]
pub enum Instr {
    // control — branches carry label DEPTHS and are resolved against the
    // runtime control stack (which records each label's operand height);
    // `end`/`else_pc` jump targets are resolved pcs
    Unreachable,
    Block { arity: u32, end: u32, params: u32 },
    Loop { arity: u32, res: u32 },
    If { arity: u32, else_pc: u32, end: u32, params: u32 },
    /// unconditional jump used for the then-branch of `if` (no ctrl change)
    Jmp { target: u32 },
    End,
    Br { depth: u32 },
    BrIf { depth: u32 },
    BrTable { targets: Vec<u32>, default: u32 },
    Return,
    Call { func: u32 },
    CallIndirect { typeidx: u32, table: u32 },
    // parametric (typed `select` needs no runtime distinction)
    Drop,
    Select,
    // variable
    LocalGet(u32),
    LocalSet(u32),
    LocalTee(u32),
    GlobalGet(u32),
    GlobalSet(u32),
    // table
    TableGet(u32),
    TableSet(u32),
    TableInit { elem: u32, table: u32 },
    ElemDrop(u32),
    TableCopy { dst: u32, src: u32 },
    TableGrow(u32),
    TableSize(u32),
    TableFill(u32),
    // memory — `align` is validated away, only `offset` matters at runtime
    Load { ty: ValType, size: u8, signed: bool, offset: u64 },
    Store { ty: ValType, size: u8, offset: u64 },
    MemorySize,
    MemoryGrow,
    MemoryInit { data: u32 },
    DataDrop(u32),
    MemoryCopy,
    MemoryFill,
    // const
    I32Const(i32),
    I64Const(i64),
    F32Const(u32),
    F64Const(u64),
    // reference
    RefNull(RefType),
    RefIsNull,
    RefFunc(u32),
    // numeric
    Num(NumOp),
}

/// A numeric instruction (name-identical to the decoded [`Op`] variants).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NumOp {
    I32Eqz,
    I32Eq,
    I32Ne,
    I32LtS,
    I32LtU,
    I32GtS,
    I32GtU,
    I32LeS,
    I32LeU,
    I32GeS,
    I32GeU,
    I64Eqz,
    I64Eq,
    I64Ne,
    I64LtS,
    I64LtU,
    I64GtS,
    I64GtU,
    I64LeS,
    I64LeU,
    I64GeS,
    I64GeU,
    F32Eq,
    F32Ne,
    F32Lt,
    F32Gt,
    F32Le,
    F32Ge,
    F64Eq,
    F64Ne,
    F64Lt,
    F64Gt,
    F64Le,
    F64Ge,
    I32Clz,
    I32Ctz,
    I32Popcnt,
    I32Add,
    I32Sub,
    I32Mul,
    I32DivS,
    I32DivU,
    I32RemS,
    I32RemU,
    I32And,
    I32Or,
    I32Xor,
    I32Shl,
    I32ShrS,
    I32ShrU,
    I32Rotl,
    I32Rotr,
    I64Clz,
    I64Ctz,
    I64Popcnt,
    I64Add,
    I64Sub,
    I64Mul,
    I64DivS,
    I64DivU,
    I64RemS,
    I64RemU,
    I64And,
    I64Or,
    I64Xor,
    I64Shl,
    I64ShrS,
    I64ShrU,
    I64Rotl,
    I64Rotr,
    F32Abs,
    F32Neg,
    F32Ceil,
    F32Floor,
    F32Trunc,
    F32Nearest,
    F32Sqrt,
    F32Add,
    F32Sub,
    F32Mul,
    F32Div,
    F32Min,
    F32Max,
    F32Copysign,
    F64Abs,
    F64Neg,
    F64Ceil,
    F64Floor,
    F64Trunc,
    F64Nearest,
    F64Sqrt,
    F64Add,
    F64Sub,
    F64Mul,
    F64Div,
    F64Min,
    F64Max,
    F64Copysign,
    I32WrapI64,
    I32TruncF32S,
    I32TruncF32U,
    I32TruncF64S,
    I32TruncF64U,
    I64ExtendI32S,
    I64ExtendI32U,
    I64TruncF32S,
    I64TruncF32U,
    I64TruncF64S,
    I64TruncF64U,
    F32ConvertI32S,
    F32ConvertI32U,
    F32ConvertI64S,
    F32ConvertI64U,
    F32DemoteF64,
    F64ConvertI32S,
    F64ConvertI32U,
    F64ConvertI64S,
    F64ConvertI64U,
    F64PromoteF32,
    I32ReinterpretF32,
    I64ReinterpretF64,
    F32ReinterpretI32,
    F64ReinterpretI64,
    I32Extend8S,
    I32Extend16S,
    I64Extend8S,
    I64Extend16S,
    I64Extend32S,
    I32TruncSatF32S,
    I32TruncSatF32U,
    I32TruncSatF64S,
    I32TruncSatF64U,
    I64TruncSatF32S,
    I64TruncSatF32U,
    I64TruncSatF64S,
    I64TruncSatF64U,

}

impl NumOp {
    /// All numeric ops in declaration order (the JIT passes the index).
    pub const ALL: &'static [NumOp] = &[
        NumOp::I32Eqz,
        NumOp::I32Eq,
        NumOp::I32Ne,
        NumOp::I32LtS,
        NumOp::I32LtU,
        NumOp::I32GtS,
        NumOp::I32GtU,
        NumOp::I32LeS,
        NumOp::I32LeU,
        NumOp::I32GeS,
        NumOp::I32GeU,
        NumOp::I64Eqz,
        NumOp::I64Eq,
        NumOp::I64Ne,
        NumOp::I64LtS,
        NumOp::I64LtU,
        NumOp::I64GtS,
        NumOp::I64GtU,
        NumOp::I64LeS,
        NumOp::I64LeU,
        NumOp::I64GeS,
        NumOp::I64GeU,
        NumOp::F32Eq,
        NumOp::F32Ne,
        NumOp::F32Lt,
        NumOp::F32Gt,
        NumOp::F32Le,
        NumOp::F32Ge,
        NumOp::F64Eq,
        NumOp::F64Ne,
        NumOp::F64Lt,
        NumOp::F64Gt,
        NumOp::F64Le,
        NumOp::F64Ge,
        NumOp::I32Clz,
        NumOp::I32Ctz,
        NumOp::I32Popcnt,
        NumOp::I32Add,
        NumOp::I32Sub,
        NumOp::I32Mul,
        NumOp::I32DivS,
        NumOp::I32DivU,
        NumOp::I32RemS,
        NumOp::I32RemU,
        NumOp::I32And,
        NumOp::I32Or,
        NumOp::I32Xor,
        NumOp::I32Shl,
        NumOp::I32ShrS,
        NumOp::I32ShrU,
        NumOp::I32Rotl,
        NumOp::I32Rotr,
        NumOp::I64Clz,
        NumOp::I64Ctz,
        NumOp::I64Popcnt,
        NumOp::I64Add,
        NumOp::I64Sub,
        NumOp::I64Mul,
        NumOp::I64DivS,
        NumOp::I64DivU,
        NumOp::I64RemS,
        NumOp::I64RemU,
        NumOp::I64And,
        NumOp::I64Or,
        NumOp::I64Xor,
        NumOp::I64Shl,
        NumOp::I64ShrS,
        NumOp::I64ShrU,
        NumOp::I64Rotl,
        NumOp::I64Rotr,
        NumOp::F32Abs,
        NumOp::F32Neg,
        NumOp::F32Ceil,
        NumOp::F32Floor,
        NumOp::F32Trunc,
        NumOp::F32Nearest,
        NumOp::F32Sqrt,
        NumOp::F32Add,
        NumOp::F32Sub,
        NumOp::F32Mul,
        NumOp::F32Div,
        NumOp::F32Min,
        NumOp::F32Max,
        NumOp::F32Copysign,
        NumOp::F64Abs,
        NumOp::F64Neg,
        NumOp::F64Ceil,
        NumOp::F64Floor,
        NumOp::F64Trunc,
        NumOp::F64Nearest,
        NumOp::F64Sqrt,
        NumOp::F64Add,
        NumOp::F64Sub,
        NumOp::F64Mul,
        NumOp::F64Div,
        NumOp::F64Min,
        NumOp::F64Max,
        NumOp::F64Copysign,
        NumOp::I32WrapI64,
        NumOp::I32TruncF32S,
        NumOp::I32TruncF32U,
        NumOp::I32TruncF64S,
        NumOp::I32TruncF64U,
        NumOp::I64ExtendI32S,
        NumOp::I64ExtendI32U,
        NumOp::I64TruncF32S,
        NumOp::I64TruncF32U,
        NumOp::I64TruncF64S,
        NumOp::I64TruncF64U,
        NumOp::F32ConvertI32S,
        NumOp::F32ConvertI32U,
        NumOp::F32ConvertI64S,
        NumOp::F32ConvertI64U,
        NumOp::F32DemoteF64,
        NumOp::F64ConvertI32S,
        NumOp::F64ConvertI32U,
        NumOp::F64ConvertI64S,
        NumOp::F64ConvertI64U,
        NumOp::F64PromoteF32,
        NumOp::I32ReinterpretF32,
        NumOp::I64ReinterpretF64,
        NumOp::F32ReinterpretI32,
        NumOp::F64ReinterpretI64,
        NumOp::I32Extend8S,
        NumOp::I32Extend16S,
        NumOp::I64Extend8S,
        NumOp::I64Extend16S,
        NumOp::I64Extend32S,
        NumOp::I32TruncSatF32S,
        NumOp::I32TruncSatF32U,
        NumOp::I32TruncSatF64S,
        NumOp::I32TruncSatF64U,
        NumOp::I64TruncSatF32S,
        NumOp::I64TruncSatF32U,
        NumOp::I64TruncSatF64S,
        NumOp::I64TruncSatF64U,
    ];

    /// Map a decoded numeric op to its bytecode form.
    pub fn from_op(op: &Op) -> Option<NumOp> {
        Some(match op {
            Op::I32Eqz => NumOp::I32Eqz,
            Op::I32Eq => NumOp::I32Eq,
            Op::I32Ne => NumOp::I32Ne,
            Op::I32LtS => NumOp::I32LtS,
            Op::I32LtU => NumOp::I32LtU,
            Op::I32GtS => NumOp::I32GtS,
            Op::I32GtU => NumOp::I32GtU,
            Op::I32LeS => NumOp::I32LeS,
            Op::I32LeU => NumOp::I32LeU,
            Op::I32GeS => NumOp::I32GeS,
            Op::I32GeU => NumOp::I32GeU,
            Op::I64Eqz => NumOp::I64Eqz,
            Op::I64Eq => NumOp::I64Eq,
            Op::I64Ne => NumOp::I64Ne,
            Op::I64LtS => NumOp::I64LtS,
            Op::I64LtU => NumOp::I64LtU,
            Op::I64GtS => NumOp::I64GtS,
            Op::I64GtU => NumOp::I64GtU,
            Op::I64LeS => NumOp::I64LeS,
            Op::I64LeU => NumOp::I64LeU,
            Op::I64GeS => NumOp::I64GeS,
            Op::I64GeU => NumOp::I64GeU,
            Op::F32Eq => NumOp::F32Eq,
            Op::F32Ne => NumOp::F32Ne,
            Op::F32Lt => NumOp::F32Lt,
            Op::F32Gt => NumOp::F32Gt,
            Op::F32Le => NumOp::F32Le,
            Op::F32Ge => NumOp::F32Ge,
            Op::F64Eq => NumOp::F64Eq,
            Op::F64Ne => NumOp::F64Ne,
            Op::F64Lt => NumOp::F64Lt,
            Op::F64Gt => NumOp::F64Gt,
            Op::F64Le => NumOp::F64Le,
            Op::F64Ge => NumOp::F64Ge,
            Op::I32Clz => NumOp::I32Clz,
            Op::I32Ctz => NumOp::I32Ctz,
            Op::I32Popcnt => NumOp::I32Popcnt,
            Op::I32Add => NumOp::I32Add,
            Op::I32Sub => NumOp::I32Sub,
            Op::I32Mul => NumOp::I32Mul,
            Op::I32DivS => NumOp::I32DivS,
            Op::I32DivU => NumOp::I32DivU,
            Op::I32RemS => NumOp::I32RemS,
            Op::I32RemU => NumOp::I32RemU,
            Op::I32And => NumOp::I32And,
            Op::I32Or => NumOp::I32Or,
            Op::I32Xor => NumOp::I32Xor,
            Op::I32Shl => NumOp::I32Shl,
            Op::I32ShrS => NumOp::I32ShrS,
            Op::I32ShrU => NumOp::I32ShrU,
            Op::I32Rotl => NumOp::I32Rotl,
            Op::I32Rotr => NumOp::I32Rotr,
            Op::I64Clz => NumOp::I64Clz,
            Op::I64Ctz => NumOp::I64Ctz,
            Op::I64Popcnt => NumOp::I64Popcnt,
            Op::I64Add => NumOp::I64Add,
            Op::I64Sub => NumOp::I64Sub,
            Op::I64Mul => NumOp::I64Mul,
            Op::I64DivS => NumOp::I64DivS,
            Op::I64DivU => NumOp::I64DivU,
            Op::I64RemS => NumOp::I64RemS,
            Op::I64RemU => NumOp::I64RemU,
            Op::I64And => NumOp::I64And,
            Op::I64Or => NumOp::I64Or,
            Op::I64Xor => NumOp::I64Xor,
            Op::I64Shl => NumOp::I64Shl,
            Op::I64ShrS => NumOp::I64ShrS,
            Op::I64ShrU => NumOp::I64ShrU,
            Op::I64Rotl => NumOp::I64Rotl,
            Op::I64Rotr => NumOp::I64Rotr,
            Op::F32Abs => NumOp::F32Abs,
            Op::F32Neg => NumOp::F32Neg,
            Op::F32Ceil => NumOp::F32Ceil,
            Op::F32Floor => NumOp::F32Floor,
            Op::F32Trunc => NumOp::F32Trunc,
            Op::F32Nearest => NumOp::F32Nearest,
            Op::F32Sqrt => NumOp::F32Sqrt,
            Op::F32Add => NumOp::F32Add,
            Op::F32Sub => NumOp::F32Sub,
            Op::F32Mul => NumOp::F32Mul,
            Op::F32Div => NumOp::F32Div,
            Op::F32Min => NumOp::F32Min,
            Op::F32Max => NumOp::F32Max,
            Op::F32Copysign => NumOp::F32Copysign,
            Op::F64Abs => NumOp::F64Abs,
            Op::F64Neg => NumOp::F64Neg,
            Op::F64Ceil => NumOp::F64Ceil,
            Op::F64Floor => NumOp::F64Floor,
            Op::F64Trunc => NumOp::F64Trunc,
            Op::F64Nearest => NumOp::F64Nearest,
            Op::F64Sqrt => NumOp::F64Sqrt,
            Op::F64Add => NumOp::F64Add,
            Op::F64Sub => NumOp::F64Sub,
            Op::F64Mul => NumOp::F64Mul,
            Op::F64Div => NumOp::F64Div,
            Op::F64Min => NumOp::F64Min,
            Op::F64Max => NumOp::F64Max,
            Op::F64Copysign => NumOp::F64Copysign,
            Op::I32WrapI64 => NumOp::I32WrapI64,
            Op::I32TruncF32S => NumOp::I32TruncF32S,
            Op::I32TruncF32U => NumOp::I32TruncF32U,
            Op::I32TruncF64S => NumOp::I32TruncF64S,
            Op::I32TruncF64U => NumOp::I32TruncF64U,
            Op::I64ExtendI32S => NumOp::I64ExtendI32S,
            Op::I64ExtendI32U => NumOp::I64ExtendI32U,
            Op::I64TruncF32S => NumOp::I64TruncF32S,
            Op::I64TruncF32U => NumOp::I64TruncF32U,
            Op::I64TruncF64S => NumOp::I64TruncF64S,
            Op::I64TruncF64U => NumOp::I64TruncF64U,
            Op::F32ConvertI32S => NumOp::F32ConvertI32S,
            Op::F32ConvertI32U => NumOp::F32ConvertI32U,
            Op::F32ConvertI64S => NumOp::F32ConvertI64S,
            Op::F32ConvertI64U => NumOp::F32ConvertI64U,
            Op::F32DemoteF64 => NumOp::F32DemoteF64,
            Op::F64ConvertI32S => NumOp::F64ConvertI32S,
            Op::F64ConvertI32U => NumOp::F64ConvertI32U,
            Op::F64ConvertI64S => NumOp::F64ConvertI64S,
            Op::F64ConvertI64U => NumOp::F64ConvertI64U,
            Op::F64PromoteF32 => NumOp::F64PromoteF32,
            Op::I32ReinterpretF32 => NumOp::I32ReinterpretF32,
            Op::I64ReinterpretF64 => NumOp::I64ReinterpretF64,
            Op::F32ReinterpretI32 => NumOp::F32ReinterpretI32,
            Op::F64ReinterpretI64 => NumOp::F64ReinterpretI64,
            Op::I32Extend8S => NumOp::I32Extend8S,
            Op::I32Extend16S => NumOp::I32Extend16S,
            Op::I64Extend8S => NumOp::I64Extend8S,
            Op::I64Extend16S => NumOp::I64Extend16S,
            Op::I64Extend32S => NumOp::I64Extend32S,
            Op::I32TruncSatF32S => NumOp::I32TruncSatF32S,
            Op::I32TruncSatF32U => NumOp::I32TruncSatF32U,
            Op::I32TruncSatF64S => NumOp::I32TruncSatF64S,
            Op::I32TruncSatF64U => NumOp::I32TruncSatF64U,
            Op::I64TruncSatF32S => NumOp::I64TruncSatF32S,
            Op::I64TruncSatF32U => NumOp::I64TruncSatF32U,
            Op::I64TruncSatF64S => NumOp::I64TruncSatF64S,
            Op::I64TruncSatF64U => NumOp::I64TruncSatF64U,
            _ => return None,
        })
    }

    /// Numeric op by index into [`NumOp::ALL`].
    pub fn from_ordinal(o: u32) -> NumOp {
        NumOp::ALL[o as usize]
    }
}

// ============================================================================
// Compilation
// ============================================================================

/// A compiled function: parameter/result types, expanded locals, flat code.
#[derive(Clone, Debug)]
pub struct Func {
    pub params: Vec<ValType>,
    pub results: Vec<ValType>,
    /// non-parameter locals, expanded from the (count, type) declarations
    pub locals: Vec<ValType>,
    pub code: Vec<Instr>,
}

/// Compile the body of `funcidx` (module-wide function index, imports first).
pub fn compile_func(m: &Module, funcidx: u32) -> Result<Func, Error> {
    let (n_imports, _, _, _) = m.import_counts();
    let code = m
        .codes
        .get(funcidx as usize - n_imports as usize)
        .ok_or_else(|| Error::Validate(alloc::format!("func index {} out of range", funcidx)))?;
    // m.funcs holds only defined funcs; funcidx is module-wide (imports first)
    let ty = &m.types[m.funcs[funcidx as usize - n_imports as usize] as usize];
    let mut locals = Vec::new();
    for (n, t) in &code.locals {
        for _ in 0..*n {
            locals.push(*t);
        }
    }
    let body = compile_body(m, &code.body)?;
    Ok(Func {
        params: ty.params.clone(),
        results: ty.results.clone(),
        locals,
        code: body,
    })
}

/// Which u32 slot of an instruction a jump fixup patches.
#[derive(Clone, Copy)]
enum Slot {
    End,
    ElsePc,
}

/// One open control frame while compiling.
struct Ctrl {
    is_loop: bool,
    /// pc of the instruction that opened the frame (the If, for else_pc)
    start: u32,
    /// (instr idx, Slot::End) fixups patched when the frame closes
    end_fixups: Vec<(usize, Slot)>,
    is_if: bool,
    has_else: bool,
}

fn patch(code: &mut [Instr], idx: usize, slot: Slot, target: u32) {
    match (&mut code[idx], slot) {
        (Instr::Block { end, .. }, Slot::End)
        | (Instr::If { end, .. }, Slot::End)
        | (Instr::Jmp { target: end }, Slot::End) => *end = target,
        (Instr::If { else_pc, .. }, Slot::ElsePc) => *else_pc = target,
        _ => unreachable!("bad jump fixup"),
    }
}

/// Block type -> (param arity, result arity).
fn block_arity(m: &Module, bt: BlockType) -> (u32, u32) {
    match bt {
        BlockType::Empty => (0, 0),
        BlockType::Val(_) => (0, 1),
        BlockType::TypeIdx(i) => {
            let t = &m.types[i as usize];
            (t.params.len() as u32, t.results.len() as u32)
        }
    }
}

fn compile_body(m: &Module, body: &[Op]) -> Result<Vec<Instr>, Error> {
    let mut code: Vec<Instr> = Vec::new();
    // function-level frame: branches to depth == ctrl.len()-1 return
    let mut ctrl: Vec<Ctrl> = alloc::vec![Ctrl {
        is_loop: false,
        start: 0,
        end_fixups: Vec::new(),
        is_if: false,
        has_else: true,
    }];
    for op in body {
        match op {
            Op::Unreachable => code.push(Instr::Unreachable),
            Op::Nop => {}
            Op::Block(bt) => {
                let (params, results) = block_arity(m, *bt);
                code.push(Instr::Block { arity: results, end: 0, params });
                let idx = code.len() - 1;
                ctrl.push(Ctrl {
                    is_loop: false,
                    start: idx as u32,
                    end_fixups: alloc::vec![(idx, Slot::End)],
                    is_if: false,
                    has_else: false,
                });
            }
            Op::Loop(bt) => {
                let (params, results) = block_arity(m, *bt);
                code.push(Instr::Loop { arity: params, res: results });
                ctrl.push(Ctrl {
                    is_loop: true,
                    start: (code.len() - 1) as u32,
                    end_fixups: Vec::new(),
                    is_if: false,
                    has_else: false,
                });
            }
            Op::If(bt) => {
                let (params, results) = block_arity(m, *bt);
                code.push(Instr::If {
                    arity: results,
                    else_pc: 0,
                    end: 0,
                    params,
                });
                let idx = code.len() - 1;
                ctrl.push(Ctrl {
                    is_loop: false,
                    start: idx as u32,
                    end_fixups: alloc::vec![(idx, Slot::End), (idx, Slot::ElsePc)],
                    is_if: true,
                    has_else: false,
                });
                // NOTE: the ElsePc slot is patched at Else, or at End when
                // the if has no else; it must not be re-patched at End.
            }
            Op::Else => {
                let c = ctrl
                    .last_mut()
                    .filter(|c| c.is_if && !c.has_else)
                    .ok_or_else(|| Error::Validate("else without if".into()))?;
                code.push(Instr::Jmp { target: 0 });
                c.end_fixups.push((code.len() - 1, Slot::End));
                let else_start = code.len() as u32;
                patch(&mut code, c.start as usize, Slot::ElsePc, else_start);
                // the ElsePc fixup is done; drop it so End doesn't re-patch
                c.end_fixups.retain(|(i, s)| !(*i == c.start as usize && matches!(s, Slot::ElsePc)));
                c.has_else = true;
            }
            Op::End => {
                code.push(Instr::End);
                if ctrl.len() > 1 {
                    let c = ctrl.pop().unwrap();
                    let end = code.len() as u32; // pc AFTER the End instr
                    for (i, slot) in &c.end_fixups {
                        patch(&mut code, *i, *slot, end);
                    }
                    // if-without-else: false condition falls through to end
                    // (the ElsePc fixup is still pending in end_fixups)
                }
            }
            Op::Br(d) => code.push(Instr::Br { depth: *d }),
            Op::BrIf(d) => code.push(Instr::BrIf { depth: *d }),
            Op::BrTable(targets, default) => code.push(Instr::BrTable {
                targets: targets.clone(),
                default: *default,
            }),
            Op::Return => code.push(Instr::Return),
            Op::Call(f) => code.push(Instr::Call { func: *f }),
            Op::CallIndirect { typeidx, tableidx } => code.push(Instr::CallIndirect {
                typeidx: *typeidx,
                table: *tableidx,
            }),
            Op::Drop => code.push(Instr::Drop),
            Op::Select(_) => code.push(Instr::Select),
            Op::LocalGet(i) => code.push(Instr::LocalGet(*i)),
            Op::LocalSet(i) => code.push(Instr::LocalSet(*i)),
            Op::LocalTee(i) => code.push(Instr::LocalTee(*i)),
            Op::GlobalGet(i) => code.push(Instr::GlobalGet(*i)),
            Op::GlobalSet(i) => code.push(Instr::GlobalSet(*i)),
            Op::TableGet(t) => code.push(Instr::TableGet(*t)),
            Op::TableSet(t) => code.push(Instr::TableSet(*t)),
            Op::TableInit { elemidx, tableidx } => code.push(Instr::TableInit {
                elem: *elemidx,
                table: *tableidx,
            }),
            Op::ElemDrop(e) => code.push(Instr::ElemDrop(*e)),
            Op::TableCopy { dst, src } => code.push(Instr::TableCopy {
                dst: *dst,
                src: *src,
            }),
            Op::TableGrow(t) => code.push(Instr::TableGrow(*t)),
            Op::TableSize(t) => code.push(Instr::TableSize(*t)),
            Op::TableFill(t) => code.push(Instr::TableFill(*t)),
            Op::Load { ty, size, signed, memarg } => code.push(Instr::Load {
                ty: *ty,
                size: *size,
                signed: *signed,
                offset: memarg.offset,
            }),
            Op::Store { ty, size, memarg } => code.push(Instr::Store {
                ty: *ty,
                size: *size,
                offset: memarg.offset,
            }),
            Op::MemorySize => code.push(Instr::MemorySize),
            Op::MemoryGrow => code.push(Instr::MemoryGrow),
            Op::MemoryInit { dataidx } => code.push(Instr::MemoryInit { data: *dataidx }),
            Op::DataDrop(d) => code.push(Instr::DataDrop(*d)),
            Op::MemoryCopy => code.push(Instr::MemoryCopy),
            Op::MemoryFill => code.push(Instr::MemoryFill),
            Op::I32Const(v) => code.push(Instr::I32Const(*v)),
            Op::I64Const(v) => code.push(Instr::I64Const(*v)),
            Op::F32Const(v) => code.push(Instr::F32Const(*v)),
            Op::F64Const(v) => code.push(Instr::F64Const(*v)),
            Op::RefNull(r) => code.push(Instr::RefNull(*r)),
            Op::RefIsNull => code.push(Instr::RefIsNull),
            Op::RefFunc(f) => code.push(Instr::RefFunc(*f)),
            op => {
                let n = NumOp::from_op(op)
                    .ok_or_else(|| Error::Validate(alloc::format!("not a numeric op: {:?}", op)))?;
                code.push(Instr::Num(n));
            }
        }
    }
    code.push(Instr::Return);
    Ok(code)
}


// ============================================================================
// Static stack layout analysis (shared by the JIT backends)
// ============================================================================

/// Operand-slot kind for JIT register-window allocation (which reg file a
/// slot's value lives in). The validator guarantees the type — hence the
/// kind — of every operand slot at every pc.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Int,
    Float,
    Ref,
}

impl Kind {
    pub fn of(ty: ValType) -> Kind {
        match ty {
            ValType::I32 | ValType::I64 => Kind::Int,
            ValType::F32 | ValType::F64 => Kind::Float,
            ValType::FuncRef | ValType::ExternRef => Kind::Ref,
        }
    }
}

/// Per-pc operand-stack layout: `depth[pc]` = operand depth at entry to the
/// instruction at `pc` (locals live below, at `frame.base + i`), `types[pc]`
/// = type of each operand slot (drives the spill tag + reg file), `starts[pc]`
/// = pc begins a fused block, `reachable[pc]` = pc is not dead after a br.
pub struct FuncLayout {
    pub depth: Vec<u32>,
    pub types: Vec<Vec<ValType>>,
    pub starts: Vec<bool>,
    pub reachable: Vec<bool>,
}

/// Is this instruction a block boundary (fused blocks end at/after it)?
pub fn is_control(i: &Instr) -> bool {
    matches!(
        i,
        Instr::Block { .. }
            | Instr::Loop { .. }
            | Instr::If { .. }
            | Instr::Jmp { .. }
            | Instr::End
            | Instr::Br { .. }
            | Instr::BrIf { .. }
            | Instr::BrTable { .. }
            | Instr::Return
            | Instr::Call { .. }
            | Instr::CallIndirect { .. }
            | Instr::Unreachable
    )
}

fn func_typeidx(m: &Module, funcidx: u32) -> u32 {
    let (n_imp, _, _, _) = m.import_counts();
    if funcidx < n_imp {
        match &m.imports[funcidx as usize].desc {
            crate::binary::ImportDesc::Func(t) => *t,
            _ => unreachable!("func import"),
        }
    } else {
        m.funcs[funcidx as usize - n_imp as usize]
    }
}

pub fn table_elem_valtype(m: &Module, tidx: u32) -> ValType {
    let (_, n_imp_t, _, _) = m.import_counts();
    let tt = if tidx < n_imp_t {
        m.imports
            .iter()
            .filter_map(|i| match &i.desc {
                crate::binary::ImportDesc::Table(t) => Some(*t),
                _ => None,
            })
            .nth(tidx as usize)
            .expect("table import")
    } else {
        m.tables[tidx as usize - n_imp_t as usize]
    };
    tt.elem.valtype()
}

pub fn global_valtype(m: &Module, gidx: u32) -> ValType {
    let (_, _, _, n_imp) = m.import_counts();
    if gidx < n_imp {
        m.imports
            .iter()
            .filter_map(|i| match &i.desc {
                crate::binary::ImportDesc::Global(g) => Some(g.val),
                _ => None,
            })
            .nth(gidx as usize)
            .expect("global import")
    } else {
        m.globals[gidx as usize - n_imp as usize].ty.val
    }
}

/// (pops, pushed type) of a numeric op.
fn numop_sig(op: NumOp) -> (u32, ValType) {
    use NumOp::*;
    match op {
        I32Clz | I32Ctz | I32Popcnt | I32Extend8S | I32Extend16S | I32WrapI64
        | I32TruncF32S | I32TruncF32U | I32TruncF64S | I32TruncF64U
        | I32TruncSatF32S | I32TruncSatF32U | I32TruncSatF64S | I32TruncSatF64U
        | I32ReinterpretF32 | I32Eqz | I64Eqz => (1, ValType::I32),
        I64Clz | I64Ctz | I64Popcnt | I64Extend8S | I64Extend16S | I64Extend32S
        | I64ExtendI32S | I64ExtendI32U
        | I64TruncF32S | I64TruncF32U | I64TruncF64S | I64TruncF64U
        | I64TruncSatF32S | I64TruncSatF32U | I64TruncSatF64S | I64TruncSatF64U
        | I64ReinterpretF64 => (1, ValType::I64),
        F32ConvertI32S | F32ConvertI32U | F32ConvertI64S | F32ConvertI64U | F32DemoteF64
        | F32ReinterpretI32 => (1, ValType::F32),
        F64ConvertI32S | F64ConvertI32U | F64ConvertI64S | F64ConvertI64U | F64PromoteF32
        | F64ReinterpretI64 => (1, ValType::F64),
        F32Eq | F32Ne | F32Lt | F32Gt | F32Le | F32Ge | F64Eq | F64Ne | F64Lt | F64Gt
        | F64Le | F64Ge | I64Eq | I64Ne | I64LtS | I64LtU | I64GtS | I64GtU | I64LeS
        | I64LeU | I64GeS | I64GeU => (2, ValType::I32),
        F32Abs | F32Neg | F32Ceil | F32Floor | F32Trunc | F32Nearest | F32Sqrt => {
            (1, ValType::F32)
        }
        F64Abs | F64Neg | F64Ceil | F64Floor | F64Trunc | F64Nearest | F64Sqrt => {
            (1, ValType::F64)
        }
        F32Add | F32Sub | F32Mul | F32Div | F32Min | F32Max | F32Copysign => (2, ValType::F32),
        F64Add | F64Sub | F64Mul | F64Div | F64Min | F64Max | F64Copysign => (2, ValType::F64),
        // i32 binary ops
        I32Eq | I32Ne | I32LtS | I32LtU | I32GtS | I32GtU | I32LeS | I32LeU | I32GeS
        | I32GeU | I32Add | I32Sub | I32Mul | I32DivS | I32DivU | I32RemS | I32RemU
        | I32And | I32Or | I32Xor | I32Shl | I32ShrS | I32ShrU | I32Rotl | I32Rotr => {
            (2, ValType::I32)
        }
        // i64 binary ops
        _ => (2, ValType::I64),
    }
}

/// Static per-pc operand layout of a compiled function (mirrors the
/// interpreter's control-stack semantics; block params are MVP-style empty,
/// exactly like the runtime).
pub fn analyze(m: &Module, f: &Func) -> FuncLayout {
    let n = f.code.len();
    // block starts: 0, after every control instr, and every jump target;
    // `targets` = pcs a branch can land on (clears dead-after-br code)
    let mut starts = alloc::vec![false; n];
    let mut targets = alloc::vec![false; n];
    if n > 0 {
        starts[0] = true;
        targets[0] = true;
    }
    for pc in 0..n {
        if is_control(&f.code[pc]) && pc + 1 < n {
            starts[pc + 1] = true;
        }
        match &f.code[pc] {
            Instr::Block { end, .. } | Instr::If { end, .. } => {
                if (*end as usize) < n {
                    starts[*end as usize] = true;
                    targets[*end as usize] = true;
                }
            }
            _ => {}
        }
        if let Instr::If { else_pc, .. } = &f.code[pc] {
            if (*else_pc as usize) < n {
                starts[*else_pc as usize] = true;
                targets[*else_pc as usize] = true;
            }
        }
        if let Instr::Jmp { target } = &f.code[pc] {
            if (*target as usize) < n {
                starts[*target as usize] = true;
                targets[*target as usize] = true;
            }
        }
        if let Instr::Loop { .. } = &f.code[pc] {
            // br to a loop lands on the body start
            if pc + 1 < n {
                starts[pc + 1] = true;
                targets[pc + 1] = true;
            }
        }
    }
    let mut depth = alloc::vec![0u32; n];
    let mut types: Vec<Vec<ValType>> = Vec::with_capacity(n);
    let mut reachable = alloc::vec![true; n];
    let locals: Vec<ValType> = f.params.iter().chain(f.locals.iter()).copied().collect();
    let mut d = 0u32;
    let mut ts: Vec<ValType> = Vec::new();
    // static ctrl stack: (operand height, branch arity, end arity, is_loop,
    // end_pc, start_pc); func-level frame first
    let mut ctrl: Vec<(u32, u32, u32, bool, u32, u32, u32)> =
        alloc::vec![(0, f.results.len() as u32, f.results.len() as u32, false, n as u32, 0, 0)];
    // branch-target overrides: pc -> (depth, types) per the runtime branch
    // semantics (truncate to label height, keep top `arity` values)
    let mut overrides: Vec<Option<(u32, Vec<ValType>)>> = (0..n).map(|_| None).collect();
    let mut branch_only_pc: Vec<bool> = Vec::with_capacity(n);
    let mut unreach = false;
    for pc in 0..n {
        // a target that is dead by fallthrough is reached only via branch:
        // its layout must follow the branch semantics (override below)
        let branch_only = unreach && targets[pc];
        if targets[pc] {
            unreach = false;
            // a branch seen earlier already fixed this target's layout;
            // continue the simulation from it
            if let Some((dd, tt)) = &overrides[pc] {
                d = *dd;
                ts = tt.clone();
            }
        }
        reachable[pc] = !unreach || targets[pc];
        branch_only_pc.push(branch_only);
        // invariant: types[pc].len() == depth[pc] (pad in unreachable code,
        // where the stack is polymorphic and the tag is never observed)
        while ts.len() < d as usize {
            ts.push(ValType::I32);
        }
        ts.truncate(d as usize);
        depth[pc] = d;
        types.push(ts.clone());
        let instr = &f.code[pc];
        // (pops, pushed type); Call/CallIndirect handled inline (need module)
        let (pops, push): (u32, Option<ValType>) = match instr {
            Instr::Unreachable | Instr::Block { .. } | Instr::Loop { .. } | Instr::End
            | Instr::Jmp { .. } | Instr::Br { .. } | Instr::Return => (0, None),
            Instr::If { .. } | Instr::BrIf { .. } | Instr::BrTable { .. } | Instr::Drop => {
                (1, None)
            }
            Instr::Select => (3, d.checked_sub(3).and_then(|i| ts.get(i as usize)).copied()),
            Instr::Call { .. } | Instr::CallIndirect { .. } => (0, None),
            Instr::LocalGet(i) => (0, Some(locals[*i as usize])),
            Instr::LocalSet(_) => (1, None),
            Instr::LocalTee(i) => {
                let t = locals[*i as usize];
                (1, Some(t))
            }
            Instr::GlobalGet(i) => (0, Some(global_valtype(m, *i))),
            Instr::GlobalSet(_) => (1, None),
            Instr::TableGet(t) => (1, Some(table_elem_valtype(m, *t))),
            Instr::RefFunc(_) => (0, Some(ValType::FuncRef)),
            Instr::TableSet(_) => (2, None),
            Instr::TableInit { .. } | Instr::TableCopy { .. } | Instr::TableFill(_)
            | Instr::MemoryInit { .. } | Instr::MemoryCopy | Instr::MemoryFill => (3, None),
            Instr::ElemDrop(_) | Instr::DataDrop(_) => (0, None),
            Instr::TableGrow(_) => (2, Some(ValType::I32)),
            Instr::TableSize(_) | Instr::MemorySize => (0, Some(ValType::I32)),
            Instr::MemoryGrow => (1, Some(ValType::I32)),
            Instr::Load { ty, .. } => (1, Some(*ty)),
            Instr::Store { .. } => (2, None),
            Instr::I32Const(_) => (0, Some(ValType::I32)),
            Instr::I64Const(_) => (0, Some(ValType::I64)),
            Instr::F32Const(_) => (0, Some(ValType::F32)),
            Instr::F64Const(_) => (0, Some(ValType::F64)),
            Instr::RefNull(r) => (0, Some(r.valtype())),
            Instr::RefIsNull => (1, Some(ValType::I32)),
            Instr::Num(op) => {
                let (p, t) = numop_sig(*op);
                (p, Some(t))
            }
        };
        let callty: Option<&crate::binary::FuncType> = match instr {
            Instr::Call { func } => Some(&m.types[func_typeidx(m, *func) as usize]),
            Instr::CallIndirect { typeidx, .. } => Some(&m.types[*typeidx as usize]),
            _ => None,
        };
        if let Some(t) = callty {
            // CallIndirect also pops the table index
            let extra = match instr {
                Instr::CallIndirect { .. } => 1,
                _ => 0,
            };
            for _ in 0..t.params.len() + extra {
                if d > 0 {
                    d -= 1;
                    ts.pop();
                }
            }
            for r in &t.results {
                d += 1;
                ts.push(*r);
            }
        } else {
            for _ in 0..pops {
                if d > 0 {
                    d -= 1;
                    ts.pop();
                }
            }
            if let Some(t) = push {
                d += 1;
                ts.push(t);
            }
        }
        // control-stack bookkeeping
        match instr {
            Instr::Block { arity, end, params } => {
                ctrl.push((d - *params, *arity, *arity, false, *end, 0, *params))
            }
            Instr::Loop { arity, res } => {
                ctrl.push((d - *arity, *arity, *res, true, 0, pc as u32 + 1, *arity))
            }
            Instr::If { arity, end, params, .. } => {
                ctrl.push((d - *params, *arity, *arity, false, *end, 0, *params))
            }
            Instr::End => {
                if ctrl.len() > 1 {
                    let c = ctrl.pop().unwrap();
                    // post-block: label height (excl params) + the top
                    // `res` values as results — matches runtime branch
                    let h = (c.0 as usize).min(ts.len());
                    let res = c.2 as usize;
                    let mut nts = ts[..h].to_vec();
                    nts.extend(ts[ts.len().saturating_sub(res)..].iter().copied());
                    ts = nts;
                    d = c.0 + c.2;
                }
            }
            Instr::Jmp { .. } => {
                // else-branch entry: the if's params (label height + params)
                let c = *ctrl.last().unwrap();
                d = c.0 + c.6;
                ts.truncate(d as usize);
            }
            Instr::Br { depth } | Instr::BrIf { depth } => {
                let ci = ctrl.len() - 1 - *depth as usize;
                let c = ctrl[ci];
                let tp = if c.3 { c.5 } else { c.4 } as usize;
                if tp < n {
                    let mut tts = ts[..(c.0 as usize).min(ts.len())].to_vec();
                    tts.extend(ts[ts.len().saturating_sub(c.1 as usize)..].iter().copied());
                    while tts.len() < (c.0 + c.1) as usize {
                        tts.push(ValType::I32);
                    }
                    tts.truncate((c.0 + c.1) as usize);
                    overrides[tp] = Some((c.0 + c.1, tts));
                }
                if matches!(instr, Instr::Br { .. }) {
                    unreach = true;
                }
            }
            Instr::BrTable { targets: tg, default } => {
                for depth in tg.iter().copied().chain(core::iter::once(*default)) {
                    let ci = ctrl.len() - 1 - depth as usize;
                    let c = ctrl[ci];
                    let tp = if c.3 { c.5 } else { c.4 } as usize;
                    if tp < n {
                        let mut tts = ts[..(c.0 as usize).min(ts.len())].to_vec();
                        tts.extend(ts[ts.len().saturating_sub(c.1 as usize)..].iter().copied());
                        while tts.len() < (c.0 + c.1) as usize {
                            tts.push(ValType::I32);
                        }
                        tts.truncate((c.0 + c.1) as usize);
                        overrides[tp] = Some((c.0 + c.1, tts));
                    }
                }
            }
            Instr::Return | Instr::Unreachable => unreach = true,
            _ => {}
        }
    }
    let _ = &branch_only_pc;
    FuncLayout { depth, types, starts, reachable }
}
