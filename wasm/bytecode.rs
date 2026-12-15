//! Validated bodies → flat `Vec<Instr>` (one big enum, grouped payloads); interp
//! and JIT both execute this bytecode, so validation is the JIT's safety net.

use alloc::vec::Vec;

use crate::binary::{BlockType, Module, Op, RefType, ValType};
use crate::Error;

/// One compiled instruction.
#[derive(Clone, Debug, PartialEq)]
pub enum Instr {
    // branches carry label DEPTHS (resolved against the runtime ctrl stack's
    // recorded heights); `end`/`else_pc` are resolved pcs
    Unreachable,
    Block {
        arity: u32,
        end: u32,
        params: u32,
    },
    Loop {
        arity: u32,
        res: u32,
    },
    If {
        arity: u32,
        else_pc: u32,
        end: u32,
        params: u32,
    },
    /// unconditional jump used for the then-branch of `if` (no ctrl change)
    Jmp {
        target: u32,
    },
    End,
    Br {
        depth: u32,
    },
    BrIf {
        depth: u32,
    },
    BrTable {
        targets: Vec<u32>,
        default: u32,
    },
    Return,
    Call {
        func: u32,
    },
    CallIndirect {
        typeidx: u32,
        table: u32,
    },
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
    TableInit {
        elem: u32,
        table: u32,
    },
    ElemDrop(u32),
    TableCopy {
        dst: u32,
        src: u32,
    },
    TableGrow(u32),
    TableSize(u32),
    TableFill(u32),
    // memory — `align` is validated away, only `offset` matters at runtime
    Load {
        ty: ValType,
        size: u8,
        signed: bool,
        offset: u64,
    },
    Store {
        ty: ValType,
        size: u8,
        offset: u64,
    },
    MemorySize,
    MemoryGrow,
    MemoryInit {
        data: u32,
    },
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

/// Numeric instrs; one list below generates the enum, [`NumOp::ALL`], and the
/// decoded-`Op` mapping (variant names identical to [`Op`]).
macro_rules! num_ops {
    ($($op:ident),* $(,)?) => {
        /// A numeric instruction (name-identical to the decoded [`Op`] variants).
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum NumOp {
            $($op),*
        }

        impl NumOp {
            /// All numeric ops in declaration order (the JIT passes the index).
            pub const ALL: &'static [NumOp] = &[$(NumOp::$op),*];

            /// Map a decoded numeric op to its bytecode form.
            pub fn from_op(op: &Op) -> Option<NumOp> {
                Some(match op {
                    $(Op::$op => NumOp::$op,)*
                    _ => return None,
                })
            }

            /// Numeric op by index into [`NumOp::ALL`].
            pub fn from_ordinal(o: u32) -> NumOp {
                NumOp::ALL[o as usize]
            }
        }
    };
}

num_ops! {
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
                code.push(Instr::Block {
                    arity: results,
                    end: 0,
                    params,
                });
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
                code.push(Instr::Loop {
                    arity: params,
                    res: results,
                });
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
                c.end_fixups
                    .retain(|(i, s)| !(*i == c.start as usize && matches!(s, Slot::ElsePc)));
                c.has_else = true;
            }
            Op::End => {
                code.push(Instr::End);
                if ctrl.len() > 1 {
                    let c = ctrl.pop().unwrap();
                    let end = code.len() as u32; // pc AFTER the End instr
                                                 // Fall-through fixups (if/else) must land ON the End so
                                                 // the runtime pops the frame; branch fixups (Block/If
                                                 // end slots) land past it because branch() already
                                                 // truncated the ctrl stack.
                    let end_instr = end - 1;
                    for (i, slot) in &c.end_fixups {
                        let fallthrough =
                            matches!((&code[*i], slot), (Instr::Jmp { .. }, Slot::End))
                                || matches!(slot, Slot::ElsePc);
                        patch(
                            &mut code,
                            *i,
                            *slot,
                            if fallthrough { end_instr } else { end },
                        );
                    }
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
            Op::Load {
                ty,
                size,
                signed,
                memarg,
            } => code.push(Instr::Load {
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

// Static stack layout analysis (shared by the JIT backends)

/// Operand-slot kind for JIT reg-window allocation; the validator guarantees
/// each slot's type (hence kind) at every pc.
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

/// Per-pc operand layout: `depth[pc]`=entry depth (locals below at
pub struct FuncLayout {
    pub depth: Vec<u32>,
    pub types: Vec<Vec<ValType>>,
    pub starts: Vec<bool>,
    pub reachable: Vec<bool>,
    /// compile-time branch target for Br/BrIf at pc (None = not a branch or
    /// func-level label = return); lets the JIT emit direct native branches.
    pub br: Vec<Option<BrInfo>>,
    /// br_table at pc -> per-target BrInfo (targets in order, default last)
    pub brt: Vec<(usize, Vec<BrInfo>)>,
}

/// Resolved branch target: native jump goes to `target` pc, after moving the
#[derive(Clone, Copy)]
pub struct BrInfo {
    pub target: u32,
    pub height: u32,
    pub arity: u32,
    pub truncate_to: u32,
    pub is_loop: bool,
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

/// Type index of module-wide func index `funcidx` (imported funcs first).
pub fn func_typeidx(m: &Module, funcidx: u32) -> u32 {
    let (n_imp, _, _, _) = m.import_counts();
    if funcidx < n_imp {
        // the funcidx-th FUNC import, not imports[funcidx] (other import
        // kinds may be interleaved)
        m.imports
            .iter()
            .filter_map(|i| match &i.desc {
                crate::binary::ImportDesc::Func(t) => Some(*t),
                _ => None,
            })
            .nth(funcidx as usize)
            .expect("func import")
    } else {
        m.funcs[funcidx as usize - n_imp as usize]
    }
}

pub fn table_elem_valtype(m: &Module, tidx: u32) -> ValType {
    let (_, n_imp_t, _, _) = m.import_counts();
    let elem = if tidx < n_imp_t {
        m.imports
            .iter()
            .filter_map(|i| match &i.desc {
                crate::binary::ImportDesc::Table(t) => Some(t.elem),
                _ => None,
            })
            .nth(tidx as usize)
            .expect("table import")
    } else {
        m.tables[tidx as usize - n_imp_t as usize].elem
    };
    elem.valtype()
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
        I32Clz | I32Ctz | I32Popcnt | I32Extend8S | I32Extend16S | I32WrapI64 | I32TruncF32S
        | I32TruncF32U | I32TruncF64S | I32TruncF64U | I32TruncSatF32S | I32TruncSatF32U
        | I32TruncSatF64S | I32TruncSatF64U | I32ReinterpretF32 | I32Eqz | I64Eqz => {
            (1, ValType::I32)
        }
        I64Clz | I64Ctz | I64Popcnt | I64Extend8S | I64Extend16S | I64Extend32S | I64ExtendI32S
        | I64ExtendI32U | I64TruncF32S | I64TruncF32U | I64TruncF64S | I64TruncF64U
        | I64TruncSatF32S | I64TruncSatF32U | I64TruncSatF64S | I64TruncSatF64U
        | I64ReinterpretF64 => (1, ValType::I64),
        F32ConvertI32S | F32ConvertI32U | F32ConvertI64S | F32ConvertI64U | F32DemoteF64
        | F32ReinterpretI32 => (1, ValType::F32),
        F64ConvertI32S | F64ConvertI32U | F64ConvertI64S | F64ConvertI64U | F64PromoteF32
        | F64ReinterpretI64 => (1, ValType::F64),
        F32Eq | F32Ne | F32Lt | F32Gt | F32Le | F32Ge | F64Eq | F64Ne | F64Lt | F64Gt | F64Le
        | F64Ge | I64Eq | I64Ne | I64LtS | I64LtU | I64GtS | I64GtU | I64LeS | I64LeU | I64GeS
        | I64GeU => (2, ValType::I32),
        F32Abs | F32Neg | F32Ceil | F32Floor | F32Trunc | F32Nearest | F32Sqrt => (1, ValType::F32),
        F64Abs | F64Neg | F64Ceil | F64Floor | F64Trunc | F64Nearest | F64Sqrt => (1, ValType::F64),
        F32Add | F32Sub | F32Mul | F32Div | F32Min | F32Max | F32Copysign => (2, ValType::F32),
        F64Add | F64Sub | F64Mul | F64Div | F64Min | F64Max | F64Copysign => (2, ValType::F64),
        // i32 binary ops
        I32Eq | I32Ne | I32LtS | I32LtU | I32GtS | I32GtU | I32LeS | I32LeU | I32GeS | I32GeU
        | I32Add | I32Sub | I32Mul | I32DivS | I32DivU | I32RemS | I32RemU | I32And | I32Or
        | I32Xor | I32Shl | I32ShrS | I32ShrU | I32Rotl | I32Rotr => (2, ValType::I32),
        // i64 binary ops
        _ => (2, ValType::I64),
    }
}

/// One open control frame in the static simulation (mirrors the runtime
/// `interp::Ctrl`).
struct CtrlFrame {
    /// operand height at entry, excluding block params (a branch truncates
    /// the stack to this)
    height: u32,
    /// label arity: a branch keeps this many top values
    arity: u32,
    /// result arity pushed at End
    end_arity: u32,
    is_loop: bool,
    end_pc: u32,
    start_pc: u32,
    params: u32,
}

/// Branch to label `c`: (target pc, depth, types) — truncate to label height,
/// keep top `arity` (= runtime branch). None = func-level label (returns).
fn branch_layout(c: &CtrlFrame, ts: &[ValType], n: u32) -> Option<(u32, u32, Vec<ValType>)> {
    let tp = if c.is_loop { c.start_pc } else { c.end_pc };
    if tp >= n {
        return None;
    }
    let mut tts = ts[..(c.height as usize).min(ts.len())].to_vec();
    tts.extend(
        ts[ts.len().saturating_sub(c.arity as usize)..]
            .iter()
            .copied(),
    );
    while tts.len() < (c.height + c.arity) as usize {
        tts.push(ValType::I32);
    }
    tts.truncate((c.height + c.arity) as usize);
    Some((tp, c.height + c.arity, tts))
}

/// Static per-pc operand layout of a compiled function (mirrors the interp's
/// ctrl-stack semantics; block params MVP-empty like the runtime).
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
    fn mark(starts: &mut [bool], targets: &mut [bool], n: usize, p: u32) {
        if (p as usize) < n {
            starts[p as usize] = true;
            targets[p as usize] = true;
        }
    }
    for pc in 0..n {
        if is_control(&f.code[pc]) && pc + 1 < n {
            starts[pc + 1] = true;
        }
        match &f.code[pc] {
            Instr::Block { end, .. } => mark(&mut starts, &mut targets, n, *end),
            Instr::If { end, else_pc, .. } => {
                mark(&mut starts, &mut targets, n, *end);
                mark(&mut starts, &mut targets, n, *else_pc);
            }
            Instr::Jmp { target } => mark(&mut starts, &mut targets, n, *target),
            // br to a loop lands on the body start (mark is bounds-checked)
            Instr::Loop { .. } => mark(&mut starts, &mut targets, n, pc as u32 + 1),
            _ => {}
        }
    }
    let mut depth = alloc::vec![0u32; n];
    let mut types: Vec<Vec<ValType>> = Vec::with_capacity(n);
    let mut reachable = alloc::vec![true; n];
    let locals: Vec<ValType> = f.params.iter().chain(f.locals.iter()).copied().collect();
    let mut d = 0u32;
    let mut ts: Vec<ValType> = Vec::new();
    // static ctrl stack; func-level frame first
    let res = f.results.len() as u32;
    let mut ctrl: Vec<CtrlFrame> = alloc::vec![CtrlFrame {
        height: 0,
        arity: res,
        end_arity: res,
        is_loop: false,
        end_pc: n as u32,
        start_pc: 0,
        params: 0,
    }];
    // branch-target overrides: pc -> (depth, types) per the runtime branch
    // semantics (truncate to label height, keep top `arity` values)
    let mut overrides: Vec<Option<(u32, Vec<ValType>)>> = (0..n).map(|_| None).collect();
    let mut br: Vec<Option<BrInfo>> = (0..n).map(|_| None).collect();
    let mut brt: Vec<(usize, Vec<BrInfo>)> = Vec::new();
    let mut unreach = false;
    for pc in 0..n {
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
            Instr::Unreachable
            | Instr::Block { .. }
            | Instr::Loop { .. }
            | Instr::End
            | Instr::Jmp { .. }
            | Instr::Br { .. }
            | Instr::Return => (0, None),
            Instr::If { .. } | Instr::BrIf { .. } | Instr::BrTable { .. } | Instr::Drop => {
                (1, None)
            }
            Instr::Select => (
                3,
                d.checked_sub(3).and_then(|i| ts.get(i as usize)).copied(),
            ),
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
            Instr::TableInit { .. }
            | Instr::TableCopy { .. }
            | Instr::TableFill(_)
            | Instr::MemoryInit { .. }
            | Instr::MemoryCopy
            | Instr::MemoryFill => (3, None),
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
            Instr::Block { arity, end, params } => ctrl.push(CtrlFrame {
                height: d - *params,
                arity: *arity,
                end_arity: *arity,
                is_loop: false,
                end_pc: *end,
                start_pc: 0,
                params: *params,
            }),
            Instr::Loop { arity, res } => ctrl.push(CtrlFrame {
                height: d - *arity,
                arity: *arity,
                end_arity: *res,
                is_loop: true,
                end_pc: 0,
                start_pc: pc as u32 + 1,
                params: *arity,
            }),
            Instr::If {
                arity, end, params, ..
            } => ctrl.push(CtrlFrame {
                height: d - *params,
                arity: *arity,
                end_arity: *arity,
                is_loop: false,
                end_pc: *end,
                start_pc: 0,
                params: *params,
            }),
            Instr::End => {
                if ctrl.len() > 1 {
                    let c = ctrl.pop().unwrap();
                    // post-block: label height (excl params) + the top
                    // `end_arity` values as results — matches runtime branch
                    let h = (c.height as usize).min(ts.len());
                    let res = c.end_arity as usize;
                    let mut nts = ts[..h].to_vec();
                    nts.extend(ts[ts.len().saturating_sub(res)..].iter().copied());
                    ts = nts;
                    d = c.height + c.end_arity;
                }
            }
            Instr::Jmp { .. } => {
                // else-branch entry: the if's params (label height + params)
                let c = ctrl.last().unwrap();
                d = c.height + c.params;
                ts.truncate(d as usize);
            }
            Instr::Br { depth } | Instr::BrIf { depth } => {
                let c = &ctrl[ctrl.len() - 1 - *depth as usize];
                if let Some((tp, dd, tts)) = branch_layout(c, &ts, n as u32) {
                    overrides[tp as usize] = Some((dd, tts));
                    let ci = ctrl.len() - 1 - *depth as usize;
                    br[pc] = Some(BrInfo {
                        target: tp,
                        height: c.height,
                        arity: c.arity,
                        truncate_to: (ci + if c.is_loop { 1 } else { 0 }) as u32,
                        is_loop: c.is_loop,
                    });
                }
                if matches!(instr, Instr::Br { .. }) {
                    unreach = true;
                }
            }
            Instr::BrTable {
                targets: tg,
                default,
            } => {
                let mut infos = Vec::new();
                for depth in tg.iter().copied().chain(core::iter::once(*default)) {
                    let c = &ctrl[ctrl.len() - 1 - depth as usize];
                    let ci = ctrl.len() - 1 - depth as usize;
                    match branch_layout(c, &ts, n as u32) {
                        Some((tp, dd, tts)) => {
                            overrides[tp as usize] = Some((dd, tts));
                            infos.push(BrInfo {
                                target: tp,
                                height: c.height,
                                arity: c.arity,
                                truncate_to: (ci + if c.is_loop { 1 } else { 0 }) as u32,
                                is_loop: c.is_loop,
                            });
                        }
                        // func-level target = return
                        None => infos.push(BrInfo {
                            target: u32::MAX,
                            height: 0,
                            arity: res,
                            truncate_to: 0,
                            is_loop: false,
                        }),
                    }
                }
                brt.push((pc, infos));
            }
            Instr::Return | Instr::Unreachable => unreach = true,
            _ => {}
        }
    }
    FuncLayout {
        depth,
        types,
        starts,
        reachable,
        br,
        brt,
    }
}
