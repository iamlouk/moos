//! Binary decoder: wasm bytes → [`Module`]. No raw hex opcode literals — every
//! opcode/section/kind is a named enum variant.

use alloc::rc::Rc;
use alloc::vec::Vec;
use core::fmt;

use crate::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValType {
    I32,
    I64,
    F32,
    F64,
    FuncRef,
    ExternRef,
}

impl ValType {
    fn from_byte(b: u8) -> Option<ValType> {
        match b {
            0x7F => Some(ValType::I32),
            0x7E => Some(ValType::I64),
            0x7D => Some(ValType::F32),
            0x7C => Some(ValType::F64),
            0x70 => Some(ValType::FuncRef),
            0x6F => Some(ValType::ExternRef),
            _ => None,
        }
    }

    pub fn byte(self) -> u8 {
        match self {
            ValType::I32 => 0x7F,
            ValType::I64 => 0x7E,
            ValType::F32 => 0x7D,
            ValType::F64 => 0x7C,
            ValType::FuncRef => 0x70,
            ValType::ExternRef => 0x6F,
        }
    }
}

impl fmt::Display for ValType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ValType::I32 => "i32",
            ValType::I64 => "i64",
            ValType::F32 => "f32",
            ValType::F64 => "f64",
            ValType::FuncRef => "funcref",
            ValType::ExternRef => "externref",
        })
    }
}

/// Reference type (typed refs stay strict: only the two MVP heap types).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefType {
    Func,
    Extern,
}

impl RefType {
    fn from_byte(b: u8) -> Option<RefType> {
        match b {
            0x70 => Some(RefType::Func),
            0x6F => Some(RefType::Extern),
            _ => None,
        }
    }

    pub fn valtype(self) -> ValType {
        match self {
            RefType::Func => ValType::FuncRef,
            RefType::Extern => ValType::ExternRef,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FuncType {
    pub params: Vec<ValType>,
    pub results: Vec<ValType>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub min: u64,
    pub max: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TableType {
    pub elem: RefType,
    pub limits: Limits,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemType {
    pub limits: Limits,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlobalType {
    pub val: ValType,
    pub mutable: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Global {
    pub ty: GlobalType,
    pub init: ConstExpr,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ImportDesc {
    Func(u32),
    Table(TableType),
    Mem(MemType),
    Global(GlobalType),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Import {
    pub module: Rc<str>,
    pub name: Rc<str>,
    pub desc: ImportDesc,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportKind {
    Func,
    Table,
    Mem,
    Global,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Export {
    pub name: Rc<str>,
    pub kind: ExportKind,
    pub idx: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ElemInit {
    Func(u32),
    Expr(ConstExpr),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ElemSegment {
    pub flags: u32,
    pub tableidx: u32,
    pub offset: Option<ConstExpr>,
    pub kind: Option<RefType>,
    pub init: Vec<ElemInit>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DataSegment {
    pub flags: u32,
    pub memidx: u32,
    pub offset: Option<ConstExpr>,
    pub data: Vec<u8>,
}

/// A constant expression (global/elem/data offsets, elem entries): a short
/// stack machine over const ops (extended-const add/sub/mul included).
#[derive(Clone, Debug, PartialEq)]
pub struct ConstExpr(pub Vec<ConstOp>);

#[derive(Clone, Debug, PartialEq)]
pub enum ConstOp {
    I32Const(i32),
    I64Const(i64),
    F32Const(u32),
    F64Const(u64),
    GlobalGet(u32),
    RefNull(RefType),
    RefFunc(u32),
    I32Add,
    I32Sub,
    I32Mul,
    I64Add,
    I64Sub,
    I64Mul,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Code {
    /// (count, type) local declarations, expanded lazily by the validator.
    pub locals: Vec<(u32, ValType)>,
    pub body: Vec<Op>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Module {
    pub types: Vec<FuncType>,
    pub imports: Vec<Import>,
    /// type index per DEFINED function; module-wide function indices add the
    /// imported funcs first (see `import_counts`)
    pub funcs: Vec<u32>,
    pub tables: Vec<TableType>,
    pub mems: Vec<MemType>,
    pub globals: Vec<Global>,
    pub exports: Vec<Export>,
    pub start: Option<u32>,
    pub elems: Vec<ElemSegment>,
    pub codes: Vec<Code>,
    pub datas: Vec<DataSegment>,
    pub data_count: Option<u32>,
}

impl Module {
    /// Human-readable summary for the `dump` one-shot.
    pub fn dump(&self) -> alloc::string::String {
        use alloc::format;
        let mut s = format!("module: {} types, {} imports, {} funcs, {} tables, {} mems, {} globals, {} exports, {} elems, {} codes, {} datas\n",
            self.types.len(), self.imports.len(), self.funcs.len(),
            self.tables.len(), self.mems.len(), self.globals.len(),
            self.exports.len(), self.elems.len(), self.codes.len(), self.datas.len());
        for (i, t) in self.types.iter().enumerate() {
            let p: Vec<alloc::string::String> = t.params.iter().map(|v| format!("{}", v)).collect();
            let r: Vec<alloc::string::String> =
                t.results.iter().map(|v| format!("{}", v)).collect();
            s.push_str(&format!(
                "  type[{}] ({}) -> ({})\n",
                i,
                p.join(" "),
                r.join(" ")
            ));
        }
        let (nf, _, _, _) = self.import_counts();
        for (i, f) in self.funcs.iter().enumerate() {
            s.push_str(&format!(
                "  func[{}] type {} ({} ops)\n",
                nf as usize + i,
                f,
                self.codes[i].body.len()
            ));
            for (n, op) in self.codes[i].body.iter().enumerate() {
                s.push_str(&format!("    op[{}] {:?}\n", n, op));
            }
        }
        for e in &self.exports {
            s.push_str(&format!("  export \"{}\" {:?} {}\n", e.name, e.kind, e.idx));
        }
        s
    }

    /// Number of imported entries per kind.
    pub fn import_counts(&self) -> (u32, u32, u32, u32) {
        let mut f = 0;
        let mut t = 0;
        let mut m = 0;
        let mut g = 0;
        for imp in &self.imports {
            match imp.desc {
                ImportDesc::Func(_) => f += 1,
                ImportDesc::Table(_) => t += 1,
                ImportDesc::Mem(_) => m += 1,
                ImportDesc::Global(_) => g += 1,
            }
        }
        (f, t, m, g)
    }

    pub fn find_export(&self, name: &str) -> Option<&Export> {
        self.exports.iter().find(|e| &*e.name == name)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockType {
    Empty,
    Val(ValType),
    TypeIdx(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemArg {
    pub align: u32,
    pub offset: u64,
}

/// One decoded instruction. Families are grouped, dhallx-Tok-style.
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    // control
    Unreachable,
    Nop,
    Block(BlockType),
    Loop(BlockType),
    If(BlockType),
    Else,
    End,
    Br(u32),
    BrIf(u32),
    BrTable(Vec<u32>, u32),
    Return,
    Call(u32),
    CallIndirect {
        typeidx: u32,
        tableidx: u32,
    },
    // parametric
    Drop,
    /// typed select: the vec must have exactly one type (checked by the
    /// validator)
    Select(Vec<ValType>),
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
        elemidx: u32,
        tableidx: u32,
    },
    ElemDrop(u32),
    TableCopy {
        dst: u32,
        src: u32,
    },
    TableGrow(u32),
    TableSize(u32),
    TableFill(u32),
    // memory — `size` is the access size in bytes, `signed` whether a
    // narrowing integer load sign-extends
    Load {
        ty: ValType,
        size: u8,
        signed: bool,
        memarg: MemArg,
    },
    Store {
        ty: ValType,
        size: u8,
        memarg: MemArg,
    },
    MemorySize,
    MemoryGrow,
    MemoryInit {
        dataidx: u32,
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
    // numeric — i32 tests/rels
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
    // i64 tests/rels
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
    // f32 tests/rels
    F32Eq,
    F32Ne,
    F32Lt,
    F32Gt,
    F32Le,
    F32Ge,
    // f64 tests/rels
    F64Eq,
    F64Ne,
    F64Lt,
    F64Gt,
    F64Le,
    F64Ge,
    // i32 unary/binary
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
    // i64 unary/binary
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
    // f32 unary/binary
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
    // f64 unary/binary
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
    // conversions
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
    // sign extension
    I32Extend8S,
    I32Extend16S,
    I64Extend8S,
    I64Extend16S,
    I64Extend32S,
    // nontrapping saturating truncation (0xFC 0..7)
    I32TruncSatF32S,
    I32TruncSatF32U,
    I32TruncSatF64S,
    I32TruncSatF64U,
    I64TruncSatF32S,
    I64TruncSatF32U,
    I64TruncSatF64S,
    I64TruncSatF64U,
}

pub struct Cursor<'a> {
    pub bytes: &'a [u8],
    pub pos: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Cursor { bytes, pos: 0 }
    }

    pub fn remaining(&self) -> usize {
        self.bytes.len() - self.pos
    }

    pub fn done(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    fn err(&self, msg: &str) -> Error {
        Error::Decode(alloc::format!("at byte {}: {}", self.pos, msg))
    }

    pub fn byte(&mut self) -> Result<u8, Error> {
        if self.pos >= self.bytes.len() {
            return Err(self.err("unexpected end of input"));
        }
        let b = self.bytes[self.pos];
        self.pos += 1;
        Ok(b)
    }

    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8], Error> {
        if self.remaining() < n {
            return Err(self.err("unexpected end of input"));
        }
        let s = &self.bytes[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }

    /// Unsigned LEB128, spec-strict (unused high bits of the final byte
    /// must be zero, at most ceil(bits/7) bytes).
    pub fn uleb(&mut self, bits: u32) -> Result<u64, Error> {
        let max_bytes = (bits as usize).div_ceil(7);
        let mut result: u64 = 0;
        for i in 0..max_bytes {
            let b = self.byte()?;
            let shift = i * 7;
            if i == max_bytes - 1 {
                let used = bits as usize - shift;
                if used < 7 && ((b & 0x7F) >> used) != 0 {
                    return Err(self.err("LEB128 integer too large"));
                }
            }
            result |= ((b & 0x7F) as u64) << shift;
            if b & 0x80 == 0 {
                return Ok(result);
            }
        }
        Err(self.err("LEB128 too long"))
    }

    pub fn u32(&mut self) -> Result<u32, Error> {
        Ok(self.uleb(32)? as u32)
    }

    /// Capacity clamp for a decoded element count: each element consumes at
    /// least one input byte, so a count larger than the remaining input is
    /// malformed — clamp so it fails as a decode error below instead of
    /// aborting on a huge allocation up front.
    pub fn cap(&self, count: u32) -> usize {
        (count as usize).min(self.remaining())
    }

    /// Signed LEB128, spec-strict: in the final byte, every value bit
    pub fn sleb(&mut self, bits: u32) -> Result<i64, Error> {
        let max_bytes = (bits as usize).div_ceil(7);
        let mut result: u64 = 0;
        for i in 0..max_bytes {
            let b = self.byte()?;
            let shift = i * 7;
            result |= ((b & 0x7F) as u64) << shift;
            if b & 0x80 == 0 {
                if i == max_bytes - 1 {
                    let sign = (result >> (bits - 1)) & 1;
                    for j in 0..7usize {
                        let vbit = shift + j;
                        if vbit >= bits as usize && ((b >> j) & 1) as u64 != sign {
                            return Err(self.err("LEB128 sign extension invalid"));
                        }
                    }
                }
                let shift = shift + 7;
                if shift < 64 && (b & 0x40) != 0 {
                    result |= !0u64 << shift;
                }
                return Ok(result as i64);
            }
        }
        Err(self.err("LEB128 too long"))
    }

    pub fn i32(&mut self) -> Result<i32, Error> {
        Ok(self.sleb(32)? as i32)
    }

    pub fn i64(&mut self) -> Result<i64, Error> {
        self.sleb(64)
    }

    pub fn f32(&mut self) -> Result<u32, Error> {
        let b = self.bytes(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn f64(&mut self) -> Result<u64, Error> {
        let b = self.bytes(8)?;
        Ok(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    /// UTF-8 validated name (rejects overlongs, surrogates, >U+10FFFF,
    /// truncated sequences).
    pub fn name(&mut self) -> Result<Rc<str>, Error> {
        let len = self.u32()? as usize;
        let raw = self.bytes(len)?;
        match core::str::from_utf8(raw) {
            Ok(s) => Ok(Rc::from(s)),
            Err(_) => Err(self.err("invalid UTF-8 in name")),
        }
    }
}

const SEC_CUSTOM: u8 = 0;
const SEC_TYPE: u8 = 1;
const SEC_IMPORT: u8 = 2;
const SEC_FUNC: u8 = 3;
const SEC_TABLE: u8 = 4;
const SEC_MEM: u8 = 5;
const SEC_GLOBAL: u8 = 6;
const SEC_EXPORT: u8 = 7;
const SEC_START: u8 = 8;
const SEC_ELEM: u8 = 9;
const SEC_CODE: u8 = 10;
const SEC_DATA: u8 = 11;
const SEC_DATACOUNT: u8 = 12;

pub fn decode(bytes: &[u8]) -> Result<Module, Error> {
    let mut c = Cursor::new(bytes);
    let magic = c.bytes(4)?;
    if magic != b"\0asm" {
        return Err(Error::Decode("bad magic".into()));
    }
    let version = c.bytes(4)?;
    if version != [1, 0, 0, 0] {
        return Err(Error::Decode("unsupported wasm version".into()));
    }

    let mut m = Module::default();
    // expected next non-custom section id; DataCount (12) may appear
    // between Elem (9) and Code (10)
    let mut next_sec: u8 = SEC_TYPE;
    while !c.done() {
        let id = c.byte()?;
        let size = c.u32()? as usize;
        if c.remaining() < size {
            return Err(c.err("section size exceeds input"));
        }
        let payload = c.bytes(size)?;
        if id == SEC_CUSTOM {
            let mut s = Cursor::new(payload);
            let _name = s.name()?; // UTF-8 validated, then skipped
            continue;
        }
        if id == SEC_DATACOUNT {
            // must appear before the code section (it slots between elem
            // and code, but is legal anywhere earlier too), at most once
            if next_sec > SEC_CODE {
                return Err(Error::Decode("data count section too late".into()));
            }
            if m.data_count.is_some() {
                return Err(Error::Decode("duplicate data count section".into()));
            }
            let mut s = Cursor::new(payload);
            m.data_count = Some(s.u32()?);
            if !s.done() {
                return Err(Error::Decode("data count section size mismatch".into()));
            }
            continue;
        }
        if id > SEC_DATA {
            return Err(Error::Decode(alloc::format!("unknown section id {}", id)));
        }
        if id < next_sec {
            return Err(Error::Decode("section out of order".into()));
        }
        next_sec = id + 1;
        let mut s = Cursor::new(payload);
        match id {
            SEC_TYPE => decode_types(&mut s, &mut m)?,
            SEC_IMPORT => decode_imports(&mut s, &mut m)?,
            SEC_FUNC => {
                let n = s.u32()?;
                for _ in 0..n {
                    m.funcs.push(s.u32()?);
                }
            }
            SEC_TABLE => decode_tables(&mut s, &mut m)?,
            SEC_MEM => {
                let n = s.u32()?;
                for _ in 0..n {
                    m.mems.push(MemType {
                        limits: decode_limits(&mut s)?,
                    });
                }
            }
            SEC_GLOBAL => {
                let n = s.u32()?;
                for _ in 0..n {
                    let ty = decode_globaltype(&mut s)?;
                    let init = decode_const_expr(&mut s)?;
                    m.globals.push(Global { ty, init });
                }
            }
            SEC_EXPORT => {
                let n = s.u32()?;
                for _ in 0..n {
                    let name = s.name()?;
                    let kind = match s.byte()? {
                        0 => ExportKind::Func,
                        1 => ExportKind::Table,
                        2 => ExportKind::Mem,
                        3 => ExportKind::Global,
                        _ => return Err(s.err("bad export kind")),
                    };
                    let idx = s.u32()?;
                    m.exports.push(Export { name, kind, idx });
                }
            }
            SEC_START => {
                m.start = Some(s.u32()?);
            }
            SEC_ELEM => decode_elems(&mut s, &mut m)?,
            SEC_CODE => {
                let n = s.u32()?;
                for _ in 0..n {
                    let entry_size = s.u32()? as usize;
                    if s.remaining() < entry_size {
                        return Err(s.err("code entry size exceeds section"));
                    }
                    let entry = s.bytes(entry_size)?;
                    m.codes.push(decode_code(entry)?);
                }
            }
            SEC_DATA => decode_datas(&mut s, &mut m)?,
            _ => unreachable!(),
        }
        if !s.done() {
            return Err(Error::Decode(alloc::format!(
                "section {} size mismatch",
                id
            )));
        }
    }

    // function/code count must match
    if m.funcs.len() != m.codes.len() {
        return Err(Error::Decode(
            "function and code section have inconsistent lengths".into(),
        ));
    }
    Ok(m)
}

fn decode_types(c: &mut Cursor, m: &mut Module) -> Result<(), Error> {
    let n = c.u32()?;
    for _ in 0..n {
        if c.byte()? != 0x60 {
            return Err(c.err("expected functype 0x60"));
        }
        let np = c.u32()?;
        let mut params = Vec::with_capacity(c.cap(np));
        for _ in 0..np {
            let b = c.byte()?;
            params.push(ValType::from_byte(b).ok_or_else(|| c.err("bad value type"))?);
        }
        let nr = c.u32()?;
        let mut results = Vec::with_capacity(c.cap(nr));
        for _ in 0..nr {
            let b = c.byte()?;
            results.push(ValType::from_byte(b).ok_or_else(|| c.err("bad value type"))?);
        }
        m.types.push(FuncType { params, results });
    }
    Ok(())
}

fn decode_imports(c: &mut Cursor, m: &mut Module) -> Result<(), Error> {
    let n = c.u32()?;
    for _ in 0..n {
        let module = c.name()?;
        let name = c.name()?;
        let desc = match c.byte()? {
            0 => ImportDesc::Func(c.u32()?),
            1 => ImportDesc::Table(TableType {
                elem: decode_reftype(c)?,
                limits: decode_limits(c)?,
            }),
            2 => ImportDesc::Mem(MemType {
                limits: decode_limits(c)?,
            }),
            3 => ImportDesc::Global(decode_globaltype(c)?),
            _ => return Err(c.err("bad import kind")),
        };
        m.imports.push(Import { module, name, desc });
    }
    Ok(())
}

fn decode_reftype(c: &mut Cursor) -> Result<RefType, Error> {
    RefType::from_byte(c.byte()?).ok_or_else(|| c.err("bad reference type"))
}

fn decode_limits(c: &mut Cursor) -> Result<Limits, Error> {
    let flags = c.byte()?;
    // flags must be exactly 0 or 1 (no shared, no memory64)
    if flags & !0x01 != 0 {
        return Err(c.err("bad limits flags"));
    }
    let min = c.uleb(64)?;
    let max = if flags & 1 != 0 {
        let max = c.uleb(64)?;
        if max < min {
            return Err(c.err("limits max < min"));
        }
        Some(max)
    } else {
        None
    };
    Ok(Limits { min, max })
}

fn decode_globaltype(c: &mut Cursor) -> Result<GlobalType, Error> {
    let b = c.byte()?;
    let val = ValType::from_byte(b).ok_or_else(|| c.err("bad value type"))?;
    let mut_byte = c.byte()?;
    if mut_byte > 1 {
        return Err(c.err("bad global mutability"));
    }
    Ok(GlobalType {
        val,
        mutable: mut_byte == 1,
    })
}

fn decode_tables(c: &mut Cursor, m: &mut Module) -> Result<(), Error> {
    let n = c.u32()?;
    for _ in 0..n {
        let b = c.byte()?;
        if b == 0x40 {
            // inline-init form: 0x40 0x00 reftype limits expr
            if c.byte()? != 0x00 {
                return Err(c.err("bad table inline-init form"));
            }
            let elem = decode_reftype(c)?;
            let limits = decode_limits(c)?;
            let _init = decode_const_expr(c)?;
            m.tables.push(TableType { elem, limits });
        } else {
            let elem = RefType::from_byte(b).ok_or_else(|| c.err("bad reference type"))?;
            let limits = decode_limits(c)?;
            m.tables.push(TableType { elem, limits });
        }
    }
    Ok(())
}

fn decode_const_expr(c: &mut Cursor) -> Result<ConstExpr, Error> {
    let mut ops = Vec::new();
    loop {
        match decode_const_op(c)? {
            ConstOpExt::End => break,
            ConstOpExt::Op(op) => ops.push(op),
        }
    }
    Ok(ConstExpr(ops))
}

enum ConstOpExt {
    Op(ConstOp),
    End,
}

fn decode_const_op(c: &mut Cursor) -> Result<ConstOpExt, Error> {
    use ConstOp::*;
    let b = c.byte()?;
    let op = match b {
        0x41 => I32Const(c.i32()?),
        0x42 => I64Const(c.i64()?),
        0x43 => F32Const(c.f32()?),
        0x44 => F64Const(c.f64()?),
        0x23 => GlobalGet(c.u32()?),
        0xD0 => RefNull(decode_reftype(c)?),
        0xD2 => RefFunc(c.u32()?),
        0x6A => I32Add,
        0x6B => I32Sub,
        0x6C => I32Mul,
        0x7C => I64Add,
        0x7D => I64Sub,
        0x7E => I64Mul,
        0x0B => return Ok(ConstOpExt::End),
        _ => return Err(c.err("bad const expr opcode")),
    };
    Ok(ConstOpExt::Op(op))
}

fn decode_elems(c: &mut Cursor, m: &mut Module) -> Result<(), Error> {
    let n = c.u32()?;
    for _ in 0..n {
        let flags = c.u32()?;
        if flags > 7 {
            return Err(c.err("bad elem segment flags"));
        }
        let (tableidx, offset, kind, init) = match flags {
            0 => {
                let offset = Some(decode_const_expr(c)?);
                let count = c.u32()?;
                let mut init = Vec::with_capacity(c.cap(count));
                for _ in 0..count {
                    init.push(ElemInit::Func(c.u32()?));
                }
                (0, offset, Some(RefType::Func), init)
            }
            1 => {
                let ek = c.byte()?;
                if ek != 0x00 {
                    return Err(c.err("bad elemkind"));
                }
                let count = c.u32()?;
                let mut init = Vec::with_capacity(c.cap(count));
                for _ in 0..count {
                    init.push(ElemInit::Func(c.u32()?));
                }
                (0, None, Some(RefType::Func), init)
            }
            2 => {
                let tableidx = c.u32()?;
                let offset = Some(decode_const_expr(c)?);
                let ek = c.byte()?;
                if ek != 0x00 {
                    return Err(c.err("bad elemkind"));
                }
                let count = c.u32()?;
                let mut init = Vec::with_capacity(c.cap(count));
                for _ in 0..count {
                    init.push(ElemInit::Func(c.u32()?));
                }
                (tableidx, offset, Some(RefType::Func), init)
            }
            3 => {
                let ek = c.byte()?;
                if ek != 0x00 {
                    return Err(c.err("bad elemkind"));
                }
                let count = c.u32()?;
                let mut init = Vec::with_capacity(c.cap(count));
                for _ in 0..count {
                    init.push(ElemInit::Func(c.u32()?));
                }
                (0, None, Some(RefType::Func), init)
            }
            4 => {
                let offset = Some(decode_const_expr(c)?);
                let count = c.u32()?;
                let mut init = Vec::with_capacity(c.cap(count));
                for _ in 0..count {
                    init.push(ElemInit::Expr(decode_const_expr(c)?));
                }
                (0, offset, None, init)
            }
            5 => {
                let rt = decode_reftype(c)?;
                let count = c.u32()?;
                let mut init = Vec::with_capacity(c.cap(count));
                for _ in 0..count {
                    init.push(ElemInit::Expr(decode_const_expr(c)?));
                }
                (0, None, Some(rt), init)
            }
            6 => {
                let tableidx = c.u32()?;
                let offset = Some(decode_const_expr(c)?);
                let rt = decode_reftype(c)?;
                let count = c.u32()?;
                let mut init = Vec::with_capacity(c.cap(count));
                for _ in 0..count {
                    init.push(ElemInit::Expr(decode_const_expr(c)?));
                }
                (tableidx, offset, Some(rt), init)
            }
            7 => {
                let rt = decode_reftype(c)?;
                let count = c.u32()?;
                let mut init = Vec::with_capacity(c.cap(count));
                for _ in 0..count {
                    init.push(ElemInit::Expr(decode_const_expr(c)?));
                }
                (0, None, Some(rt), init)
            }
            _ => unreachable!(),
        };
        m.elems.push(ElemSegment {
            flags,
            tableidx,
            offset,
            kind,
            init,
        });
    }
    Ok(())
}

fn decode_datas(c: &mut Cursor, m: &mut Module) -> Result<(), Error> {
    let n = c.u32()?;
    for _ in 0..n {
        let flags = c.u32()?;
        match flags {
            0 => {
                let offset = Some(decode_const_expr(c)?);
                let len = c.u32()? as usize;
                let data = c.bytes(len)?.to_vec();
                m.datas.push(DataSegment {
                    flags,
                    memidx: 0,
                    offset,
                    data,
                });
            }
            1 => {
                let len = c.u32()? as usize;
                let data = c.bytes(len)?.to_vec();
                m.datas.push(DataSegment {
                    flags,
                    memidx: 0,
                    offset: None,
                    data,
                });
            }
            2 => {
                let memidx = c.u32()?;
                let offset = Some(decode_const_expr(c)?);
                let len = c.u32()? as usize;
                let data = c.bytes(len)?.to_vec();
                m.datas.push(DataSegment {
                    flags,
                    memidx,
                    offset,
                    data,
                });
            }
            _ => return Err(c.err("bad data segment flags")),
        }
    }
    Ok(())
}

fn decode_code(entry: &[u8]) -> Result<Code, Error> {
    let mut c = Cursor::new(entry);
    let nlocals = c.u32()?;
    let mut locals = Vec::with_capacity(c.cap(nlocals));
    for _ in 0..nlocals {
        let count = c.u32()?;
        let b = c.byte()?;
        let ty = ValType::from_byte(b).ok_or_else(|| c.err("bad local type"))?;
        locals.push((count, ty));
    }
    let mut body = Vec::new();
    while !c.done() {
        body.push(decode_op(&mut c)?);
    }
    Ok(Code { locals, body })
}

fn memarg(c: &mut Cursor) -> Result<MemArg, Error> {
    let align = c.u32()?;
    let offset = c.uleb(64)?;
    Ok(MemArg { align, offset })
}

fn decode_op(c: &mut Cursor) -> Result<Op, Error> {
    use Op::*;
    let b = c.byte()?;
    let op = match b {
        0x00 => Unreachable,
        0x01 => Nop,
        0x02 => Block(decode_blocktype(c)?),
        0x03 => Loop(decode_blocktype(c)?),
        0x04 => If(decode_blocktype(c)?),
        0x05 => Else,
        0x0B => End,
        0x0C => Br(c.u32()?),
        0x0D => BrIf(c.u32()?),
        0x0E => {
            let n = c.u32()?;
            let mut targets = Vec::with_capacity(c.cap(n));
            for _ in 0..n {
                targets.push(c.u32()?);
            }
            let default = c.u32()?;
            BrTable(targets, default)
        }
        0x0F => Return,
        0x10 => Call(c.u32()?),
        0x11 => CallIndirect {
            typeidx: c.u32()?,
            tableidx: c.u32()?,
        },
        0x1A => Drop,
        0x1B => Select(Vec::new()),
        0x1C => {
            let n = c.u32()?;
            let mut tys = Vec::with_capacity(c.cap(n));
            for _ in 0..n {
                let b = c.byte()?;
                tys.push(ValType::from_byte(b).ok_or_else(|| c.err("bad select type"))?);
            }
            Select(tys)
        }
        0x20 => LocalGet(c.u32()?),
        0x21 => LocalSet(c.u32()?),
        0x22 => LocalTee(c.u32()?),
        0x23 => GlobalGet(c.u32()?),
        0x24 => GlobalSet(c.u32()?),
        0x25 => TableGet(c.u32()?),
        0x26 => TableSet(c.u32()?),
        0x28 => Load {
            ty: ValType::I32,
            size: 4,
            signed: false,
            memarg: memarg(c)?,
        },
        0x29 => Load {
            ty: ValType::I64,
            size: 8,
            signed: false,
            memarg: memarg(c)?,
        },
        0x2A => Load {
            ty: ValType::F32,
            size: 4,
            signed: false,
            memarg: memarg(c)?,
        },
        0x2B => Load {
            ty: ValType::F64,
            size: 8,
            signed: false,
            memarg: memarg(c)?,
        },
        0x2C => Load {
            ty: ValType::I32,
            size: 1,
            signed: true,
            memarg: memarg(c)?,
        },
        0x2D => Load {
            ty: ValType::I32,
            size: 1,
            signed: false,
            memarg: memarg(c)?,
        },
        0x2E => Load {
            ty: ValType::I32,
            size: 2,
            signed: true,
            memarg: memarg(c)?,
        },
        0x2F => Load {
            ty: ValType::I32,
            size: 2,
            signed: false,
            memarg: memarg(c)?,
        },
        0x30 => Load {
            ty: ValType::I64,
            size: 1,
            signed: true,
            memarg: memarg(c)?,
        },
        0x31 => Load {
            ty: ValType::I64,
            size: 1,
            signed: false,
            memarg: memarg(c)?,
        },
        0x32 => Load {
            ty: ValType::I64,
            size: 2,
            signed: true,
            memarg: memarg(c)?,
        },
        0x33 => Load {
            ty: ValType::I64,
            size: 2,
            signed: false,
            memarg: memarg(c)?,
        },
        0x34 => Load {
            ty: ValType::I64,
            size: 4,
            signed: true,
            memarg: memarg(c)?,
        },
        0x35 => Load {
            ty: ValType::I64,
            size: 4,
            signed: false,
            memarg: memarg(c)?,
        },
        0x36 => Store {
            ty: ValType::I32,
            size: 4,
            memarg: memarg(c)?,
        },
        0x37 => Store {
            ty: ValType::I64,
            size: 8,
            memarg: memarg(c)?,
        },
        0x38 => Store {
            ty: ValType::F32,
            size: 4,
            memarg: memarg(c)?,
        },
        0x39 => Store {
            ty: ValType::F64,
            size: 8,
            memarg: memarg(c)?,
        },
        0x3A => Store {
            ty: ValType::I32,
            size: 1,
            memarg: memarg(c)?,
        },
        0x3B => Store {
            ty: ValType::I32,
            size: 2,
            memarg: memarg(c)?,
        },
        0x3C => Store {
            ty: ValType::I64,
            size: 1,
            memarg: memarg(c)?,
        },
        0x3D => Store {
            ty: ValType::I64,
            size: 2,
            memarg: memarg(c)?,
        },
        0x3E => Store {
            ty: ValType::I64,
            size: 4,
            memarg: memarg(c)?,
        },
        0x3F => {
            let zero = c.byte()?;
            if zero != 0 {
                return Err(c.err("memory.size reserved byte must be 0"));
            }
            MemorySize
        }
        0x40 => {
            let zero = c.byte()?;
            if zero != 0 {
                return Err(c.err("memory.grow reserved byte must be 0"));
            }
            MemoryGrow
        }
        0x41 => I32Const(c.i32()?),
        0x42 => I64Const(c.i64()?),
        0x43 => F32Const(c.f32()?),
        0x44 => F64Const(c.f64()?),
        0xD0 => RefNull(decode_reftype(c)?),
        0xD1 => RefIsNull,
        0xD2 => RefFunc(c.u32()?),
        0x45 => I32Eqz,
        0x46 => I32Eq,
        0x47 => I32Ne,
        0x48 => I32LtS,
        0x49 => I32LtU,
        0x4A => I32GtS,
        0x4B => I32GtU,
        0x4C => I32LeS,
        0x4D => I32LeU,
        0x4E => I32GeS,
        0x4F => I32GeU,
        0x50 => I64Eqz,
        0x51 => I64Eq,
        0x52 => I64Ne,
        0x53 => I64LtS,
        0x54 => I64LtU,
        0x55 => I64GtS,
        0x56 => I64GtU,
        0x57 => I64LeS,
        0x58 => I64LeU,
        0x59 => I64GeS,
        0x5A => I64GeU,
        0x5B => F32Eq,
        0x5C => F32Ne,
        0x5D => F32Lt,
        0x5E => F32Gt,
        0x5F => F32Le,
        0x60 => F32Ge,
        0x61 => F64Eq,
        0x62 => F64Ne,
        0x63 => F64Lt,
        0x64 => F64Gt,
        0x65 => F64Le,
        0x66 => F64Ge,
        0x67 => I32Clz,
        0x68 => I32Ctz,
        0x69 => I32Popcnt,
        0x6A => I32Add,
        0x6B => I32Sub,
        0x6C => I32Mul,
        0x6D => I32DivS,
        0x6E => I32DivU,
        0x6F => I32RemS,
        0x70 => I32RemU,
        0x71 => I32And,
        0x72 => I32Or,
        0x73 => I32Xor,
        0x74 => I32Shl,
        0x75 => I32ShrS,
        0x76 => I32ShrU,
        0x77 => I32Rotl,
        0x78 => I32Rotr,
        0x79 => I64Clz,
        0x7A => I64Ctz,
        0x7B => I64Popcnt,
        0x7C => I64Add,
        0x7D => I64Sub,
        0x7E => I64Mul,
        0x7F => I64DivS,
        0x80 => I64DivU,
        0x81 => I64RemS,
        0x82 => I64RemU,
        0x83 => I64And,
        0x84 => I64Or,
        0x85 => I64Xor,
        0x86 => I64Shl,
        0x87 => I64ShrS,
        0x88 => I64ShrU,
        0x89 => I64Rotl,
        0x8A => I64Rotr,
        0x8B => F32Abs,
        0x8C => F32Neg,
        0x8D => F32Ceil,
        0x8E => F32Floor,
        0x8F => F32Trunc,
        0x90 => F32Nearest,
        0x91 => F32Sqrt,
        0x92 => F32Add,
        0x93 => F32Sub,
        0x94 => F32Mul,
        0x95 => F32Div,
        0x96 => F32Min,
        0x97 => F32Max,
        0x98 => F32Copysign,
        0x99 => F64Abs,
        0x9A => F64Neg,
        0x9B => F64Ceil,
        0x9C => F64Floor,
        0x9D => F64Trunc,
        0x9E => F64Nearest,
        0x9F => F64Sqrt,
        0xA0 => F64Add,
        0xA1 => F64Sub,
        0xA2 => F64Mul,
        0xA3 => F64Div,
        0xA4 => F64Min,
        0xA5 => F64Max,
        0xA6 => F64Copysign,
        0xA7 => I32WrapI64,
        0xA8 => I32TruncF32S,
        0xA9 => I32TruncF32U,
        0xAA => I32TruncF64S,
        0xAB => I32TruncF64U,
        0xAC => I64ExtendI32S,
        0xAD => I64ExtendI32U,
        0xAE => I64TruncF32S,
        0xAF => I64TruncF32U,
        0xB0 => I64TruncF64S,
        0xB1 => I64TruncF64U,
        0xB2 => F32ConvertI32S,
        0xB3 => F32ConvertI32U,
        0xB4 => F32ConvertI64S,
        0xB5 => F32ConvertI64U,
        0xB6 => F32DemoteF64,
        0xB7 => F64ConvertI32S,
        0xB8 => F64ConvertI32U,
        0xB9 => F64ConvertI64S,
        0xBA => F64ConvertI64U,
        0xBB => F64PromoteF32,
        0xBC => I32ReinterpretF32,
        0xBD => I64ReinterpretF64,
        0xBE => F32ReinterpretI32,
        0xBF => F64ReinterpretI64,
        0xC0 => I32Extend8S,
        0xC1 => I32Extend16S,
        0xC2 => I64Extend8S,
        0xC3 => I64Extend16S,
        0xC4 => I64Extend32S,
        0xFC => decode_fc(c)?,
        _ => return Err(c.err("unknown opcode")),
    };
    Ok(op)
}

fn decode_fc(c: &mut Cursor) -> Result<Op, Error> {
    use Op::*;
    let sub = c.u32()?;
    let op = match sub {
        0 => I32TruncSatF32S,
        1 => I32TruncSatF32U,
        2 => I32TruncSatF64S,
        3 => I32TruncSatF64U,
        4 => I64TruncSatF32S,
        5 => I64TruncSatF32U,
        6 => I64TruncSatF64S,
        7 => I64TruncSatF64U,
        8 => {
            let dataidx = c.u32()?;
            let zero = c.byte()?;
            if zero != 0 {
                return Err(c.err("memory.init reserved byte must be 0"));
            }
            MemoryInit { dataidx }
        }
        9 => {
            let dataidx = c.u32()?;
            let zero = c.byte()?;
            if zero != 0 {
                return Err(c.err("data.drop reserved byte must be 0"));
            }
            DataDrop(dataidx)
        }
        10 => {
            // memory.copy: both reserved bytes must be 0 (no multi-memory)
            for _ in 0..2 {
                if c.byte()? != 0 {
                    return Err(c.err("memory.copy reserved byte must be 0"));
                }
            }
            MemoryCopy
        }
        11 => {
            // memory.fill: both reserved bytes must be 0 (no multi-memory)
            for _ in 0..2 {
                if c.byte()? != 0 {
                    return Err(c.err("memory.fill reserved byte must be 0"));
                }
            }
            MemoryFill
        }
        12 => {
            let elemidx = c.u32()?;
            let tableidx = c.u32()?;
            TableInit { elemidx, tableidx }
        }
        13 => {
            let elemidx = c.u32()?;
            ElemDrop(elemidx)
        }
        14 => {
            let dst = c.u32()?;
            let src = c.u32()?;
            TableCopy { dst, src }
        }
        15 => TableGrow(c.u32()?),
        16 => TableSize(c.u32()?),
        17 => TableFill(c.u32()?),
        _ => return Err(c.err("unknown 0xFC opcode")),
    };
    Ok(op)
}

fn decode_blocktype(c: &mut Cursor) -> Result<BlockType, Error> {
    // peek without consuming: a value type / 0x40 is a single byte,
    // anything else is a multi-value type index (SLEB33)
    let b = *c
        .bytes
        .get(c.pos)
        .ok_or_else(|| c.err("unexpected end of input"))?;
    match b {
        0x40 => {
            c.pos += 1;
            Ok(BlockType::Empty)
        }
        0x7F => {
            c.pos += 1;
            Ok(BlockType::Val(ValType::I32))
        }
        0x7E => {
            c.pos += 1;
            Ok(BlockType::Val(ValType::I64))
        }
        0x7D => {
            c.pos += 1;
            Ok(BlockType::Val(ValType::F32))
        }
        0x7C => {
            c.pos += 1;
            Ok(BlockType::Val(ValType::F64))
        }
        0x70 => {
            c.pos += 1;
            Ok(BlockType::Val(ValType::FuncRef))
        }
        0x6F => {
            c.pos += 1;
            Ok(BlockType::Val(ValType::ExternRef))
        }
        _ => {
            let idx = c.sleb(33)?;
            if idx < 0 {
                return Err(c.err("bad block type"));
            }
            Ok(BlockType::TypeIdx(idx as u32))
        }
    }
}
