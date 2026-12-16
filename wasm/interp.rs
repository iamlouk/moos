//! Bytecode VM: match-dispatch over an explicit value stack + frame pools
//! (never C-stack recursion — nothing >2 KiB on a kernel stack; a trap kills
//! the guest instance, never the host).

use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;
use core::fmt::Display;

use hashbrown::HashMap;

use crate::binary::{
    ConstExpr, ConstOp, ElemInit, ExportKind, GlobalType, ImportDesc, Module, RefType, TableType,
    ValType,
};
use crate::bytecode::{compile_func, Func, Instr, NumOp};
use crate::Error;

/// Maximum simultaneous call frames (the C engine bounded its frame pool the
/// same way); deeper recursion traps instead of exhausting memory.
const MAX_CALL_DEPTH: usize = 1024;

/// WebAssembly page size (64 KiB).
pub const PAGE_SIZE: usize = 65536;

/// `Instance::fb_off` value when no framebuffer region is mapped.
pub const FB_NONE: u32 = u32::MAX;
/// Max memory size in pages: the 4 GiB spec limit on hosts, a 16 MiB cap in
/// the kernel so a guest module cannot exhaust kernel memory at instantiate.
#[cfg(not(feature = "kernel"))]
pub const MAX_PAGES: u64 = 65536;
#[cfg(feature = "kernel")]
pub const MAX_PAGES: u64 = 256;
/// Max table entries (spec allows 2^32-1; cap so a guest module cannot
/// force a huge allocation at instantiate or via table.grow).
#[cfg(not(feature = "kernel"))]
pub const MAX_TABLE_ENTRIES: u64 = 1 << 24;
#[cfg(feature = "kernel")]
pub const MAX_TABLE_ENTRIES: u64 = 1 << 20;

/// Runtime trap reasons (spec trap conditions + resource limits). The
/// `Display` strings are the exact wast assertion texts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trap {
    Unreachable,
    OutOfBoundsMemory,
    OutOfBoundsTable,
    IndirectCallTypeMismatch,
    UndefinedElement,
    UninitializedElement,
    InvalidConversionToInteger,
    IntegerOverflow,
    IntegerDivideByZero,
    CallStackExhausted,
    OutOfFuel,
}

impl Display for Trap {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        use Trap::*;
        f.write_str(match self {
            Unreachable => "unreachable",
            OutOfBoundsMemory => "out of bounds memory access",
            OutOfBoundsTable => "out of bounds table access",
            IndirectCallTypeMismatch => "indirect call type mismatch",
            UndefinedElement => "undefined element",
            UninitializedElement => "uninitialized element",
            InvalidConversionToInteger => "invalid conversion to integer",
            IntegerOverflow => "integer overflow",
            IntegerDivideByZero => "integer divide by zero",
            CallStackExhausted => "call stack exhausted",
            OutOfFuel => "out of fuel",
        })
    }
}

/// One runtime value. Floats are raw bits so bit-ops never canonicalize.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Val {
    I32(i32),
    I64(i64),
    F32(u32),
    F64(u64),
    /// `Some(funcidx)`; `None` is null (funcidx is instance-relative)
    FuncRef(Option<u32>),
    /// host extern handle; 0 is null
    ExternRef(u64),
}

impl Val {
    pub fn default(ty: ValType) -> Val {
        match ty {
            ValType::I32 => Val::I32(0),
            ValType::I64 => Val::I64(0),
            ValType::F32 => Val::F32(0),
            ValType::F64 => Val::F64(0),
            ValType::FuncRef => Val::FuncRef(None),
            ValType::ExternRef => Val::ExternRef(0),
        }
    }

    pub fn ty(&self) -> ValType {
        match self {
            Val::I32(_) => ValType::I32,
            Val::I64(_) => ValType::I64,
            Val::F32(_) => ValType::F32,
            Val::F64(_) => ValType::F64,
            Val::FuncRef(_) => ValType::FuncRef,
            Val::ExternRef(_) => ValType::ExternRef,
        }
    }

    pub fn is_null(&self) -> bool {
        match self {
            Val::FuncRef(f) => f.is_none(),
            Val::ExternRef(h) => *h == 0,
            _ => unreachable!("not a reference"),
        }
    }
}

/// Operand stack as a repr(C) buffer so JIT code can address slots via the
/// `layout` consts (a Vec has no stable layout to encode against).
#[repr(C)]
pub struct Stack {
    pub ptr: *mut Val,
    pub cap: usize,
    pub len: usize,
}

impl Default for Stack {
    fn default() -> Self {
        Self::new()
    }
}

impl Stack {
    pub fn new() -> Stack {
        // pre-allocate so the buffer pointer is always valid: JIT window
        // spills write slots even when the interp never pushed anything
        let mut s = Stack {
            ptr: core::ptr::null_mut(),
            cap: 0,
            len: 0,
        };
        s.grow();
        s
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub(crate) fn grow(&mut self) {
        let new_cap = if self.cap == 0 { 8 } else { self.cap * 2 };
        let layout = alloc::alloc::Layout::array::<Val>(new_cap).unwrap();
        let p = if self.cap == 0 {
            unsafe { alloc::alloc::alloc(layout) }
        } else {
            let old = alloc::alloc::Layout::array::<Val>(self.cap).unwrap();
            unsafe { alloc::alloc::realloc(self.ptr as *mut u8, old, layout.size()) }
        };
        assert!(!p.is_null(), "stack alloc failed");
        self.ptr = p as *mut Val;
        self.cap = new_cap;
    }

    pub fn push(&mut self, v: Val) {
        if self.len == self.cap {
            self.grow();
        }
        unsafe { *self.ptr.add(self.len) = v };
        self.len += 1;
    }

    pub fn pop(&mut self) -> Option<Val> {
        if self.len == 0 {
            return None;
        }
        self.len -= 1;
        Some(unsafe { *self.ptr.add(self.len) })
    }

    pub fn truncate(&mut self, n: usize) {
        self.len = self.len.min(n);
    }

    /// Move top `arity` values down to `height`, set len — the in-place
    /// branch/return fixup; grows in the rare polymorphic case (height+arity>len).
    pub fn move_top(&mut self, height: usize, arity: usize) {
        debug_assert!(height <= self.len && arity <= self.len);
        if height + arity > self.cap {
            // rare: height + arity grows past the current length; grow so the
            // copy below stays in bounds
            while self.cap < height + arity {
                self.grow();
            }
        }
        if height + arity != self.len {
            // overlapping copy is fine: ptr::copy behaves like memmove
            unsafe {
                core::ptr::copy(self.ptr.add(self.len - arity), self.ptr.add(height), arity);
            }
        }
        self.len = height + arity;
    }

    /// Read slot `i` directly (validated code stays in bounds; the hot
    /// local.get path skips the slice bounds check).
    #[inline(always)]
    pub fn slot(&self, i: usize) -> Val {
        debug_assert!(i < self.len);
        unsafe { *self.ptr.add(i) }
    }

    /// Write slot `i` directly (validated code stays in bounds).
    #[inline(always)]
    pub fn set_slot(&mut self, i: usize, v: Val) {
        debug_assert!(i < self.len);
        unsafe { *self.ptr.add(i) = v };
    }

    pub fn last(&self) -> Option<&Val> {
        let n = self.len;
        if n == 0 {
            None
        } else {
            Some(&self.as_slice()[n - 1])
        }
    }

    pub fn last_mut(&mut self) -> Option<&mut Val> {
        let n = self.len;
        if n == 0 {
            None
        } else {
            Some(&mut self[n - 1])
        }
    }

    pub fn extend(&mut self, iter: impl IntoIterator<Item = Val>) {
        for v in iter {
            self.push(v);
        }
    }

    pub fn extend_from_slice(&mut self, s: &[Val]) {
        for v in s {
            self.push(*v);
        }
    }

    pub fn as_slice(&self) -> &[Val] {
        if self.len == 0 {
            return &[];
        }
        unsafe { core::slice::from_raw_parts(self.ptr, self.len) }
    }

    /// Drain the stack into a Vec (used at the end of a run).
    pub fn take(&mut self) -> Vec<Val> {
        let v = self.as_slice().to_vec();
        self.truncate(0);
        v
    }
}

impl core::ops::Index<usize> for Stack {
    type Output = Val;
    fn index(&self, i: usize) -> &Val {
        &self.as_slice()[i]
    }
}

impl core::ops::IndexMut<usize> for Stack {
    fn index_mut(&mut self, i: usize) -> &mut Val {
        unsafe { &mut *self.ptr.add(i) }
    }
}

impl Drop for Stack {
    fn drop(&mut self) {
        if self.cap > 0 {
            unsafe {
                alloc::alloc::dealloc(
                    self.ptr as *mut u8,
                    alloc::alloc::Layout::array::<Val>(self.cap).unwrap(),
                )
            }
        }
    }
}

/// Byte offsets JIT code relies on; Val's internals aren't nameable via
/// offset_of! (enum), so payload-off + tag values are pinned by the layout test.
pub(crate) mod layout {
    pub const VAL_SIZE: usize = core::mem::size_of::<super::Val>();
    pub const VAL_TAG_OFF: usize = 0;
    pub const VAL_PAYLOAD_OFF: usize = 8;
    pub const VM_STACK: usize = core::mem::offset_of!(super::Vm, stack);
    pub const VM_CUR: usize = core::mem::offset_of!(super::Vm, cur);
    pub const STACK_PTR: usize = core::mem::offset_of!(super::Stack, ptr);
    pub const STACK_LEN: usize = core::mem::offset_of!(super::Stack, len);
    pub const STACK_CAP: usize = core::mem::offset_of!(super::Stack, cap);
    pub const FRAME_PC: usize = core::mem::offset_of!(super::Frame, pc);
    pub const FRAME_BASE: usize = core::mem::offset_of!(super::Frame, base);
    pub const FRAME_INST: usize = core::mem::offset_of!(super::Frame, inst_ptr);
    pub const INST_GLOBALS: usize = core::mem::offset_of!(super::Instance, globals_ptr);
    pub const INST_MEM_PTR: usize = core::mem::offset_of!(super::Instance, mem0_ptr);
    pub const INST_MEM_LEN: usize = core::mem::offset_of!(super::Instance, mem0_len);
    pub const GLOBAL_VAL: usize = core::mem::offset_of!(super::Global, val);
    pub const GLOBAL_SIZE: usize = core::mem::size_of::<super::Global>();
}

// Float semantics (spec NaN propagation + toward-zero truncation)

const F32_QUIET: u32 = 0x0040_0000;
const F32_PAYLOAD: u32 = 0x003F_FFFF;
const F32_CANONICAL: u32 = 0x7FC0_0000;
const F64_QUIET: u64 = 0x0008_0000_0000_0000;
const F64_PAYLOAD: u64 = 0x0007_FFFF_FFFF_FFFF;
const F64_CANONICAL: u64 = 0x7FF8_0000_0000_0000;

/// Arithmetic float result NaN rule: arithmetic-NaN input -> its payload
/// quieted, else canonical NaN. Bit-ops (abs/neg/copysign) bypass this.
fn nan_f32(inputs: &[u32], out: f32) -> u32 {
    if out.is_nan() {
        for &b in inputs {
            if f32::from_bits(b).is_nan() && b & F32_PAYLOAD != 0 {
                return b | F32_QUIET;
            }
        }
        F32_CANONICAL
    } else {
        out.to_bits()
    }
}

fn nan_f64(inputs: &[u64], out: f64) -> u64 {
    if out.is_nan() {
        for &b in inputs {
            if f64::from_bits(b).is_nan() && b & F64_PAYLOAD != 0 {
                return b | F64_QUIET;
            }
        }
        F64_CANONICAL
    } else {
        out.to_bits()
    }
}

/// Wasm min/max differ from Rust's `f32::min`/`max`: a NaN operand must
/// produce NaN (Rust returns the other operand), and min(+0,-0) = -0.
fn f32_min(a: f32, b: f32) -> f32 {
    if a.is_nan() || b.is_nan() {
        return f32::from_bits(F32_CANONICAL); // nan_f32 re-derives from inputs
    }
    if a == b {
        return if a.is_sign_negative() { a } else { b };
    }
    a.min(b)
}

fn f32_max(a: f32, b: f32) -> f32 {
    if a.is_nan() || b.is_nan() {
        return f32::from_bits(F32_CANONICAL);
    }
    if a == b {
        return if a.is_sign_negative() { b } else { a };
    }
    a.max(b)
}

fn f64_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        return f64::from_bits(F64_CANONICAL);
    }
    if a == b {
        return if a.is_sign_negative() { a } else { b };
    }
    a.min(b)
}

fn f64_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        return f64::from_bits(F64_CANONICAL);
    }
    if a == b {
        return if a.is_sign_negative() { b } else { a };
    }
    a.max(b)
}

/// trunc: NaN -> "invalid conversion to integer"; out-of-range -> "integer
/// overflow" (toward zero, so -0.9 -> 0 is in range for unsigned).
fn trunc_to_i32(t: f64, signed: bool) -> Result<i32, Trap> {
    if signed {
        if (-2147483648.0..2147483648.0).contains(&t) {
            Ok(t as i32)
        } else {
            Err(Trap::IntegerOverflow)
        }
    } else if t > -1.0 && t < 4294967296.0 {
        Ok(t as u32 as i32)
    } else {
        Err(Trap::IntegerOverflow)
    }
}

fn trunc_to_i64(t: f64, signed: bool) -> Result<i64, Trap> {
    if signed {
        if (-9223372036854775808.0..9223372036854775808.0).contains(&t) {
            Ok(t as i64)
        } else {
            Err(Trap::IntegerOverflow)
        }
    } else if t > -1.0 && t < 18446744073709551616.0 {
        Ok(t as u64 as i64)
    } else {
        Err(Trap::IntegerOverflow)
    }
}

fn trunc_f32(x: f32, signed: bool, wide: bool) -> Result<i64, Trap> {
    if x.is_nan() {
        return Err(Trap::InvalidConversionToInteger);
    }
    let t = crate::math::f32_trunc(x) as f64;
    if wide {
        trunc_to_i64(t, signed)
    } else {
        trunc_to_i32(t, signed).map(|v| v as i64)
    }
}

fn trunc_f64(x: f64, signed: bool, wide: bool) -> Result<i64, Trap> {
    if x.is_nan() {
        return Err(Trap::InvalidConversionToInteger);
    }
    let t = crate::math::f64_trunc(x);
    if wide {
        trunc_to_i64(t, signed)
    } else {
        trunc_to_i32(t, signed).map(|v| v as i64)
    }
}

/// Saturating variants: NaN -> 0, out-of-range clamps (no trap).
fn trunc_sat_i32(t: f64, signed: bool) -> i32 {
    if signed {
        if t < -2147483648.0 {
            i32::MIN
        } else if t >= 2147483648.0 {
            i32::MAX
        } else {
            t as i32
        }
    } else if t <= -1.0 {
        0
    } else if t >= 4294967296.0 {
        u32::MAX as i32
    } else {
        t as u32 as i32
    }
}

fn trunc_sat_i64(t: f64, signed: bool) -> i64 {
    if signed {
        if t < -9223372036854775808.0 {
            i64::MIN
        } else if t >= 9223372036854775808.0 {
            i64::MAX
        } else {
            t as i64
        }
    } else if t <= -1.0 {
        0
    } else if t >= 18446744073709551616.0 {
        u64::MAX as i64
    } else {
        t as u64 as i64
    }
}

pub struct Memory {
    pub data: Vec<u8>,
    pub max: Option<u64>,
}

impl Memory {
    pub fn new(min: u64, max: Option<u64>) -> Result<Memory, Error> {
        let len = min as usize * PAGE_SIZE;
        let mut data = Vec::new();
        // try_reserve, not vec![..]: a failed alloc must be an error, never
        // the allocator's OOM panic (which would kill the kernel host)
        data.try_reserve(len).map_err(|_| {
            Error::Host(alloc::format!("memory minimum {min} pages: out of memory"))
        })?;
        data.resize(len, 0);
        Ok(Memory { data, max })
    }

    pub fn size_pages(&self) -> u32 {
        (self.data.len() / PAGE_SIZE) as u32
    }

    /// Grow by `delta` pages: old size on success, -1 if the new size would
    /// exceed the declared max or the 4 GiB spec limit, or the allocation
    /// fails (a guest must get -1, not an OOM panic).
    pub fn grow(&mut self, delta: u32) -> i32 {
        let old = self.size_pages() as u64;
        let new = old + delta as u64;
        if new > MAX_PAGES || self.max.is_some_and(|m| new > m) {
            return -1;
        }
        let new_len = new as usize * PAGE_SIZE;
        if self.data.try_reserve(new_len - self.data.len()).is_err() {
            return -1;
        }
        self.data.resize(new_len, 0);
        old as i32
    }
}

pub struct Table {
    pub elems: Vec<Val>,
    pub max: Option<u64>,
    pub elem: RefType,
}

impl Table {
    pub fn new(ty: &TableType) -> Result<Table, Error> {
        let null = Val::default(ty.elem.valtype());
        let mut elems = Vec::new();
        elems.try_reserve(ty.limits.min as usize).map_err(|_| {
            Error::Host(alloc::format!(
                "table minimum {} entries: out of memory",
                ty.limits.min
            ))
        })?;
        elems.resize(ty.limits.min as usize, null);
        Ok(Table {
            elems,
            max: ty.limits.max,
            elem: ty.elem,
        })
    }
}

/// Host func. `Link` = cross-instance func via the serve `register` map (the
/// Rc keeps the source alive, so a dropped source can't dangle).
#[derive(Clone)]
pub enum HostFunc {
    /// unresolved import: accepts anything, returns nothing observable
    Nop,
    /// spectest print_*: no effect on the protocol (the host tool prints to
    /// stderr, the kernel drops it)
    Print,
    Link {
        inst: Rc<Instance>,
        func: u32,
    },
    /// WASI preview1 host call (ops table in wasi.rs)
    WASI {
        op: crate::wasi::WASIOp,
        be: crate::wasi::SharedBackend,
    },
    /// WASI preview2 host call (ops table in wasi2.rs; shares the backend
    /// and the fd/string-table implementations with preview1)
    WASI2 {
        op: crate::wasi2::WASI2Op,
        be: crate::wasi::SharedBackend,
    },
    /// moos.* host call (framebuffer; ops table in wasi.rs)
    Moos {
        op: crate::wasi::MoosOp,
        be: crate::wasi::SharedBackend,
    },
}

#[derive(Clone)]
pub enum FuncInst {
    WASM {
        typeidx: u32,
        func: Rc<Func>,
        /// JIT-compiled blocks (Some when the JIT backend compiled this func)
        jit: Option<Rc<dyn crate::jit::CompiledFunc>>,
    },
    Host {
        typeidx: u32,
        host: HostFunc,
    },
}

/// One global: fixed layout so JIT code can address it via `layout` offsets.
#[repr(C)]
pub struct Global {
    pub val: Val,
    pub mutable: bool,
}

pub struct Instance {
    pub module: Rc<Module>,
    /// imported functions first
    pub funcs: Vec<FuncInst>,
    pub tables: RefCell<Vec<Table>>,
    pub mems: RefCell<Vec<Memory>>,
    pub globals: RefCell<Vec<Global>>,
    /// elem segments; dropped segments are empty
    pub elems: RefCell<Vec<Vec<Val>>>,
    /// data segments; dropped segments are empty
    pub datas: RefCell<Vec<Vec<u8>>>,
    // raw caches for JIT code, synced at instantiation and memory.grow
    /// buffer of `globals` (never resized after instantiation)
    pub globals_ptr: *mut Global,
    /// buffer + byte length of mems[0] (updated on grow); Cell so the cache
    /// can be refreshed through a shared &Instance
    pub mem0_ptr: core::cell::Cell<*mut u8>,
    pub mem0_len: core::cell::Cell<usize>,
    /// byte offset of the framebuffer region in mems[0] (FB_NONE = unmapped)
    pub fb_off: core::cell::Cell<u32>,
}

// Store: resident instances + the module-name registry (wast `register`)

pub struct Store {
    instances: Vec<(String, Rc<Instance>)>,
    registered: HashMap<Rc<str>, Rc<Instance>>,
    wasi: Option<crate::wasi::SharedBackend>,
    /// compile functions with the JIT at instantiation (serve --backend jit)
    use_jit: bool,
}

impl Default for Store {
    fn default() -> Self {
        Self::new()
    }
}

impl Store {
    pub fn new() -> Store {
        Store {
            instances: Vec::new(),
            registered: HashMap::new(),
            wasi: None,
            use_jit: false,
        }
    }

    pub fn set_jit(&mut self, on: bool) {
        self.use_jit = on;
    }

    pub fn set_wasi(&mut self, be: crate::wasi::SharedBackend) {
        self.wasi = Some(be);
    }

    pub fn add_instance(&mut self, id: &str, inst: Rc<Instance>) {
        if let Some(e) = self.instances.iter_mut().find(|(i, _)| i == id) {
            e.1 = inst;
        } else {
            self.instances.push((String::from(id), inst));
        }
    }

    pub fn get_instance(&self, id: &str) -> Option<&Rc<Instance>> {
        self.instances.iter().find(|(i, _)| i == id).map(|(_, v)| v)
    }

    pub fn remove_instance(&mut self, id: &str) -> bool {
        let before = self.instances.len();
        self.instances.retain(|(i, _)| i != id);
        self.instances.len() != before
    }

    pub fn register(&mut self, name: &str, id: &str) -> Result<(), Error> {
        let inst = self
            .get_instance(id)
            .ok_or_else(|| Error::Host(alloc::format!("no instance '{}'", id)))?
            .clone();
        self.registered.insert(Rc::from(name), inst);
        Ok(())
    }

    /// Reject memory imports/definitions whose minimum exceeds MAX_PAGES:
    /// instantiating would try to allocate it up front and OOM-abort.
    fn check_mem_min(min: u64) -> Result<(), Error> {
        if min > MAX_PAGES {
            return Err(Error::Host(alloc::format!(
                "memory minimum {} pages exceeds the {} page limit",
                min,
                MAX_PAGES
            )));
        }
        Ok(())
    }

    /// Same for table minimums (16 bytes per entry).
    fn check_table_min(min: u64) -> Result<(), Error> {
        if min > MAX_TABLE_ENTRIES {
            return Err(Error::Host(alloc::format!(
                "table minimum {} entries exceeds the {} entry limit",
                min,
                MAX_TABLE_ENTRIES
            )));
        }
        Ok(())
    }

    /// Decode + validate + instantiate; the instance stays resident under `id`.
    pub fn load_module(&mut self, id: &str, bytes: &[u8]) -> Result<(), Error> {
        let module = Rc::new(crate::binary::decode(bytes)?);
        crate::validate::validate(&module)?;
        let inst = self.instantiate(module)?;
        self.add_instance(id, inst);
        Ok(())
    }

    pub fn instantiate(&self, module: Rc<Module>) -> Result<Rc<Instance>, Error> {
        let (n_imp_funcs, _, _, _) = module.import_counts();
        let mut funcs: Vec<FuncInst> = Vec::new();
        let mut globals: Vec<Global> = Vec::new();
        let mut mems: Vec<Memory> = Vec::new();
        for imp in &module.imports {
            match &imp.desc {
                ImportDesc::Func(typeidx) => {
                    let host =
                        self.resolve_func_import(&imp.module, &imp.name, *typeidx, &module)?;
                    funcs.push(FuncInst::Host {
                        typeidx: *typeidx,
                        host,
                    });
                }
                ImportDesc::Global(gt) => {
                    let v = self.resolve_global_import(&imp.module, &imp.name, gt);
                    globals.push(Global {
                        val: v,
                        mutable: gt.mutable,
                    });
                }
                ImportDesc::Mem(mt) => {
                    // spectest memory gets a 1-page host backing even when
                    // the import declares min 0 (spec-interpreter default)
                    let min = if imp.module.as_ref() == "spectest" {
                        mt.limits.min.max(1)
                    } else {
                        mt.limits.min
                    };
                    Self::check_mem_min(mt.limits.min)?;
                    mems.push(Memory::new(min, mt.limits.max)?);
                }
                ImportDesc::Table(_) => {
                    return Err(Error::Host(alloc::format!(
                        "table import \"{}\".\"{}\" is not supported",
                        imp.module,
                        imp.name
                    )));
                }
            }
        }
        // module.mems/funcs/globals/tables hold only DEFINED entries
        // (imports live in module.imports); funcs[] here is module-wide
        for mt in &module.mems {
            Self::check_mem_min(mt.limits.min)?;
            mems.push(Memory::new(mt.limits.min, mt.limits.max)?);
        }
        for (i, &typeidx) in module.funcs.iter().enumerate() {
            let func = Rc::new(compile_func(&module, n_imp_funcs + i as u32)?);
            funcs.push(FuncInst::WASM {
                typeidx,
                func,
                jit: None,
            });
        }
        for t in &module.tables {
            Self::check_table_min(t.limits.min)?;
        }
        let mut tables: Vec<Table> = Vec::new();
        for t in &module.tables {
            let mut tab = Table::new(t)?;
            if let Some(init) = &t.init {
                // table init exprs see only imported globals (table section
                // precedes the global section); `globals` holds those here
                let v = eval_const(init, &globals)?;
                tab.elems.fill(v);
            }
            tables.push(tab);
        }
        for g in &module.globals {
            let v = eval_const(&g.init, &globals)?;
            globals.push(Global {
                val: v,
                mutable: g.ty.mutable,
            });
        }
        let globals_ptr = globals.as_ptr() as *mut Global;
        let (mem0_ptr, mem0_len) = match mems.first() {
            Some(m) => (m.data.as_ptr() as *mut u8, m.data.len()),
            None => (core::ptr::null_mut(), 0),
        };
        let mut inst = Rc::new(Instance {
            module: module.clone(),
            funcs,
            tables: RefCell::new(tables),
            mems: RefCell::new(mems),
            globals: RefCell::new(globals),
            elems: RefCell::new(Vec::new()),
            datas: RefCell::new(Vec::new()),
            globals_ptr,
            mem0_ptr: core::cell::Cell::new(mem0_ptr),
            mem0_len: core::cell::Cell::new(mem0_len),
            fb_off: core::cell::Cell::new(FB_NONE),
        });
        // active elem/data segments: bounds-checked and applied, then
        // implicitly dropped per spec
        self.init_elems(&inst)?;
        self.init_datas(&inst)?;
        // note: inst is still uniquely owned here (not yet shared)
        if self.use_jit {
            let inst_mut = Rc::get_mut(&mut inst).expect("fresh instance");
            crate::jit::compile_module(self, inst_mut)?;
        }
        if let Some(start) = module.start {
            self.invoke(&inst, start, &[])?;
        }
        Ok(inst)
    }

    /// Func import -> registered instance's same-typed export, spectest print
    /// (no-op), or nop (unresolved func imports never fail linking). WASI
    /// preview1/preview2 / moos imports must declare the exact signature —
    /// a mismatch is a link error, never a runtime pop of the wrong type.
    fn resolve_func_import(
        &self,
        module: &str,
        name: &str,
        typeidx: u32,
        m: &Module,
    ) -> Result<HostFunc, Error> {
        if let Some(src) = self.registered.get(module) {
            if let Some(e) = src.module.find_export(name) {
                if e.kind == ExportKind::Func {
                    // e.idx is module-wide (imports first) — also covers
                    // re-exported imported funcs
                    let want = &m.types[typeidx as usize];
                    let got = &src.module.types
                        [crate::bytecode::func_typeidx(&src.module, e.idx) as usize];
                    if want == got {
                        return Ok(HostFunc::Link {
                            inst: src.clone(),
                            func: e.idx,
                        });
                    }
                }
            }
        }
        if module == "spectest" {
            return Ok(HostFunc::Print);
        }
        if module == crate::wasi::P1_MODULE || module == crate::wasi::MOOS_MODULE {
            let is_p1 = module == crate::wasi::P1_MODULE;
            let (p, r) = if is_p1 {
                crate::wasi::wasi_signature(crate::wasi::wasi_op(name))
            } else {
                crate::wasi::moos_signature(crate::wasi::moos_op(name))
            };
            let t = &m.types[typeidx as usize];
            if t.params != p || t.results != r {
                return Err(Error::Host(alloc::format!(
                    "incompatible import type for \"{}\".\"{}\"",
                    module,
                    name
                )));
            }
            return Ok(match self.wasi.clone() {
                Some(be) if is_p1 => HostFunc::WASI {
                    op: crate::wasi::wasi_op(name),
                    be,
                },
                Some(be) => HostFunc::Moos {
                    op: crate::wasi::moos_op(name),
                    be,
                },
                None => HostFunc::Nop,
            });
        }
        // wasip2 interface modules (`wasi:cli/...`, `wasi:filesystem/...`,
        // with or without the `@0.2.x` suffix): same signature check, the
        // ops table lives in wasi2.rs
        if crate::wasi2::is_p2_module(module) {
            let op = crate::wasi2::lookup(module, name);
            let (p, r) = crate::wasi2::signature(op);
            let t = &m.types[typeidx as usize];
            if t.params != p || t.results != r {
                return Err(Error::Host(alloc::format!(
                    "incompatible import type for \"{}\".\"{}\"",
                    module,
                    name
                )));
            }
            return Ok(match self.wasi.clone() {
                Some(be) => HostFunc::WASI2 { op, be },
                None => HostFunc::Nop,
            });
        }
        Ok(HostFunc::Nop)
    }

    /// spectest globals have the spec-interpreter default values; any other
    /// global import is zero.
    fn resolve_global_import(&self, module: &str, name: &str, gt: &GlobalType) -> Val {
        if module == "spectest" {
            match (name, gt.val) {
                ("global_i32", ValType::I32) => return Val::I32(666),
                ("global_i64", ValType::I64) => return Val::I64(666),
                ("global_f32", ValType::F32) => return Val::F32(1143383654), // 666.6f
                ("global_f64", ValType::F64) => return Val::F64(4649074691427585229), // 666.6
                _ => {}
            }
        }
        Val::default(gt.val)
    }

    fn init_elems(&self, inst: &Rc<Instance>) -> Result<(), Error> {
        let mut elems: Vec<Vec<Val>> = Vec::new();
        for seg in &inst.module.elems {
            let mut vals: Vec<Val> = Vec::with_capacity(seg.init.len());
            for init in &seg.init {
                vals.push(match init {
                    ElemInit::Func(f) => Val::FuncRef(Some(*f)),
                    ElemInit::Expr(e) => eval_const(e, &inst.globals.borrow())?,
                });
            }
            if let Some(offset_expr) = &seg.offset {
                let offset = eval_const(offset_expr, &inst.globals.borrow())?;
                let off = match offset {
                    Val::I32(v) => v as u32 as u64,
                    _ => unreachable!("validated elem offset"),
                };
                let mut tables = inst.tables.borrow_mut();
                let table = tables
                    .get_mut(seg.tableidx as usize)
                    .ok_or(Error::Trap(Trap::OutOfBoundsTable))?;
                let end = off + vals.len() as u64;
                if end > table.elems.len() as u64 {
                    return Err(Error::Trap(Trap::OutOfBoundsTable));
                }
                for (i, v) in vals.iter().enumerate() {
                    table.elems[off as usize + i] = *v;
                }
                elems.push(Vec::new()); // implicit elem.drop
            } else {
                elems.push(vals);
            }
        }
        *inst.elems.borrow_mut() = elems;
        Ok(())
    }

    fn init_datas(&self, inst: &Rc<Instance>) -> Result<(), Error> {
        let mut datas: Vec<Vec<u8>> = Vec::new();
        for seg in &inst.module.datas {
            if let Some(offset_expr) = &seg.offset {
                let offset = eval_const(offset_expr, &inst.globals.borrow())?;
                let off = match offset {
                    Val::I32(v) => v as u32 as u64,
                    _ => unreachable!("validated data offset"),
                };
                let mut mems = inst.mems.borrow_mut();
                let mem = mems
                    .first_mut()
                    .ok_or(Error::Trap(Trap::OutOfBoundsMemory))?;
                let end = off + seg.data.len() as u64;
                if end > mem.data.len() as u64 {
                    return Err(Error::Trap(Trap::OutOfBoundsMemory));
                }
                mem.data[off as usize..end as usize].copy_from_slice(&seg.data);
                datas.push(Vec::new()); // implicit data.drop
            } else {
                datas.push(seg.data.clone());
            }
        }
        *inst.datas.borrow_mut() = datas;
        Ok(())
    }

    /// Invoke an exported function by name.
    pub fn invoke_export(
        &self,
        inst: &Rc<Instance>,
        name: &str,
        args: &[Val],
    ) -> Result<Vec<Val>, Error> {
        let e = inst
            .module
            .find_export(name)
            .ok_or_else(|| Error::Host(alloc::format!("unknown export '{}'", name)))?;
        if e.kind != ExportKind::Func {
            return Err(Error::Host(alloc::format!("'{}' is not a function", name)));
        }
        let nparams = match &inst.funcs[e.idx as usize] {
            FuncInst::WASM { typeidx, .. } | FuncInst::Host { typeidx, .. } => {
                inst.module.types[*typeidx as usize].params.len()
            }
        };
        if args.len() != nparams {
            return Err(Error::Host(alloc::format!(
                "arg count mismatch ({} vs {})",
                args.len(),
                nparams
            )));
        }
        self.invoke(inst, e.idx, args)
    }

    /// Invoke a function by module-wide index.
    pub fn invoke(&self, inst: &Rc<Instance>, func: u32, args: &[Val]) -> Result<Vec<Val>, Error> {
        if self.use_jit {
            if let FuncInst::WASM { jit: Some(_), .. } = &inst.funcs[func as usize] {
                return crate::jit::run(self, inst, func, args);
            }
        }
        let mut vm = Vm::new();
        vm.stack_mut().extend_from_slice(args);
        vm.call(inst.clone(), func)?;
        vm.run()
    }

    pub fn get_global_export(&self, inst: &Rc<Instance>, name: &str) -> Result<Val, Error> {
        let e = inst
            .module
            .find_export(name)
            .ok_or_else(|| Error::Host(alloc::format!("unknown export '{}'", name)))?;
        if e.kind != ExportKind::Global {
            return Err(Error::Host(alloc::format!("'{}' is not a global", name)));
        }
        Ok(inst.globals.borrow()[e.idx as usize].val)
    }

    pub fn set_global_export(&self, inst: &Rc<Instance>, name: &str, v: Val) -> Result<(), Error> {
        let e = inst
            .module
            .find_export(name)
            .ok_or_else(|| Error::Host(alloc::format!("unknown export '{}'", name)))?;
        if e.kind != ExportKind::Global {
            return Err(Error::Host(alloc::format!("'{}' is not a global", name)));
        }
        let mut globals = inst.globals.borrow_mut();
        let g = &mut globals[e.idx as usize];
        if !g.mutable {
            return Err(Error::Host(alloc::format!(
                "global '{}' is immutable",
                name
            )));
        }
        if g.val.ty() != v.ty() {
            return Err(Error::Host(alloc::format!(
                "global '{}' type mismatch",
                name
            )));
        }
        g.val = v;
        Ok(())
    }
}

/// Evaluate a constant expression (global/elem/data offsets, elem entries).
/// `global.get` may only reference imported globals (validation guarantees).
fn eval_const(expr: &ConstExpr, globals: &[Global]) -> Result<Val, Error> {
    let mut stack: Vec<Val> = Vec::new();
    for op in &expr.0 {
        match op {
            ConstOp::I32Const(v) => stack.push(Val::I32(*v)),
            ConstOp::I64Const(v) => stack.push(Val::I64(*v)),
            ConstOp::F32Const(v) => stack.push(Val::F32(*v)),
            ConstOp::F64Const(v) => stack.push(Val::F64(*v)),
            ConstOp::GlobalGet(i) => stack.push(globals[*i as usize].val),
            ConstOp::RefNull(r) => stack.push(Val::default(r.valtype())),
            ConstOp::RefFunc(f) => stack.push(Val::FuncRef(Some(*f))),
            ConstOp::I32Add | ConstOp::I32Sub | ConstOp::I32Mul => {
                let b = stack.pop().unwrap();
                let a = stack.pop().unwrap();
                let (a, b) = match (a, b) {
                    (Val::I32(a), Val::I32(b)) => (a, b),
                    _ => unreachable!("validated const expr"),
                };
                let r = match op {
                    ConstOp::I32Add => a.wrapping_add(b),
                    ConstOp::I32Sub => a.wrapping_sub(b),
                    _ => a.wrapping_mul(b),
                };
                stack.push(Val::I32(r));
            }
            ConstOp::I64Add | ConstOp::I64Sub | ConstOp::I64Mul => {
                let b = stack.pop().unwrap();
                let a = stack.pop().unwrap();
                let (a, b) = match (a, b) {
                    (Val::I64(a), Val::I64(b)) => (a, b),
                    _ => unreachable!("validated const expr"),
                };
                let r = match op {
                    ConstOp::I64Add => a.wrapping_add(b),
                    ConstOp::I64Sub => a.wrapping_sub(b),
                    _ => a.wrapping_mul(b),
                };
                stack.push(Val::I64(r));
            }
        }
    }
    Ok(stack.pop().unwrap())
}

/// One runtime control-frame entry (one per open block/loop/if): records the
/// operand height at entry so a branch can truncate the stack correctly.
#[derive(Clone, Copy)]
pub(crate) struct Ctrl {
    pub(crate) height: usize,
    pub(crate) arity: u32,
    pub(crate) end_pc: usize,
    pub(crate) start_pc: usize,
    pub(crate) is_loop: bool,
}

pub(crate) struct Frame {
    pub inst: Rc<Instance>,
    /// raw view of `inst` for JIT code (RcBox header makes `inst` itself
    /// unusable as a machine-code pointer)
    pub inst_ptr: *const Instance,
    pub code: Rc<Func>,
    pub funcidx: u32,
    pub pc: usize,
    pub base: usize,
    pub(crate) ctrl: Vec<Ctrl>,
}

/// Where a call ends up after resolving host links.
enum CallTarget {
    WASM(Rc<Instance>, u32),
    Host(HostFunc, usize, Vec<ValType>),
}

/// Upper bound on ctrl-stack capacity kept in the pool (avoids retaining a
/// huge Vec from one deep-nesting call).
const CTRL_POOL_MAX_CAP: usize = 64;

pub struct Vm {
    stack: Stack,
    frames: Vec<Frame>,
    /// recycled ctrl stacks of returned frames (avoids one Vec alloc per call)
    ctrl_pool: Vec<Vec<Ctrl>>,
    /// raw pointer to `frames.last()` for JIT code (Vec layout is opaque)
    cur: *mut Frame,
    /// set by a JIT helper when a trap must unwind the run
    trap: Option<Trap>,
    /// set by a JIT helper when a host call exits the guest (proc_exit)
    exit: Option<u32>,
}

impl Vm {
    pub(crate) fn new() -> Vm {
        Vm {
            stack: Stack::new(),
            frames: Vec::new(),
            ctrl_pool: Vec::new(),
            cur: core::ptr::null_mut(),
            trap: None,
            exit: None,
        }
    }

    pub(crate) fn stack_mut(&mut self) -> &mut Stack {
        &mut self.stack
    }

    pub(crate) fn frames_mut(&mut self) -> &mut Vec<Frame> {
        &mut self.frames
    }

    pub(crate) fn set_trap(&mut self, t: Trap) {
        self.trap = Some(t);
    }

    pub(crate) fn take_trap(&mut self) -> Option<Trap> {
        self.trap.take()
    }

    pub(crate) fn set_exit(&mut self, code: u32) {
        self.exit = Some(code);
    }

    pub(crate) fn take_exit(&mut self) -> Option<u32> {
        self.exit.take()
    }

    pub(crate) fn grow_stack_pub(&mut self) {
        self.stack.grow();
    }

    /// Frame protocol entry points shared by interp and JIT.
    pub(crate) fn push_call(&mut self, inst: Rc<Instance>, func: u32) -> Result<(), Error> {
        self.call(inst, func)
    }

    pub(crate) fn call_pub(&mut self, inst: Rc<Instance>, func: u32) -> Result<(), Error> {
        self.call(inst, func)
    }

    pub(crate) fn ret_pub(&mut self) {
        self.ret()
    }

    pub(crate) fn branch_pub(&mut self, depth: u32) {
        self.branch(depth)
    }

    pub(crate) fn exec_num_pub(&mut self, op: NumOp) -> Result<(), Error> {
        self.exec_num(op)
    }

    pub(crate) fn exec_pub(&mut self, _inst: &Rc<Instance>, instr: Instr) -> Result<(), Error> {
        // exec_instr reads the instance from the frame, so the hot loop needs
        // no Rc clone per instruction
        self.exec_instr(&instr)
    }
}

impl Vm {
    fn call(&mut self, inst: Rc<Instance>, func: u32) -> Result<(), Error> {
        match self.resolve(inst.clone(), func) {
            CallTarget::WASM(inst, func) => {
                if self.frames.len() >= MAX_CALL_DEPTH {
                    return Err(Error::Trap(Trap::CallStackExhausted));
                }
                let code = match &inst.funcs[func as usize] {
                    FuncInst::WASM { func, .. } => func.clone(),
                    _ => unreachable!(),
                };
                let base = self.stack.len() - code.params.len();
                for t in &code.locals {
                    let v = Val::default(*t);
                    self.stack.push(v);
                }
                let inst_ptr = Rc::as_ptr(&inst);
                let mut ctrl = self.ctrl_pool.pop().unwrap_or_default();
                ctrl.clear();
                // function-level label: branches to it return
                ctrl.push(Ctrl {
                    height: base,
                    arity: code.results.len() as u32,
                    end_pc: code.code.len(),
                    start_pc: 0,
                    is_loop: false,
                });
                self.frames.push(Frame {
                    inst,
                    inst_ptr,
                    code,
                    funcidx: func,
                    pc: 0,
                    base,
                    ctrl,
                });
                self.cur = self.frames.last_mut().unwrap() as *mut Frame;
                Ok(())
            }
            CallTarget::Host(host, nparams, results) => {
                self.call_host(inst, host, nparams, &results)
            }
        }
    }

    fn resolve(&self, mut inst: Rc<Instance>, mut func: u32) -> CallTarget {
        loop {
            match inst.funcs[func as usize].clone() {
                FuncInst::WASM { .. } => return CallTarget::WASM(inst, func),
                FuncInst::Host { host, typeidx } => match host {
                    HostFunc::Link { inst: t, func: f } => {
                        inst = t;
                        func = f;
                    }
                    leaf => {
                        let ty = &inst.module.types[typeidx as usize];
                        return CallTarget::Host(leaf, ty.params.len(), ty.results.clone());
                    }
                },
            }
        }
    }

    fn call_host(
        &mut self,
        inst: Rc<Instance>,
        host: HostFunc,
        nparams: usize,
        results: &[ValType],
    ) -> Result<(), Error> {
        match host {
            // spectest print_* / unresolved imports: no observable effect on
            // the protocol; results (if any) are type-correct zeros
            HostFunc::Nop | HostFunc::Print => {
                self.stack.truncate(self.stack.len() - nparams);
                for ty in results {
                    let v = Val::default(*ty);
                    self.stack.push(v);
                }
                Ok(())
            }
            HostFunc::Link { .. } => unreachable!("links are resolved"),
            HostFunc::WASI { op, be } => {
                // wasi::call pops the params and pushes the results itself
                crate::wasi::call(op, &inst, &mut self.stack, &mut *be.borrow_mut())
            }
            HostFunc::WASI2 { op, be } => {
                crate::wasi2::call(op, &inst, &mut self.stack, &mut *be.borrow_mut())
            }
            HostFunc::Moos { op, be } => {
                crate::wasi::moos_call(op, &inst, &mut self.stack, &mut *be.borrow_mut())
            }
        }
    }

    fn ret(&mut self) {
        if let Some(mut frame) = self.frames.pop() {
            let n = frame.code.results.len();
            let base = frame.base;
            if frame.ctrl.capacity() <= CTRL_POOL_MAX_CAP {
                frame.ctrl.clear();
                self.ctrl_pool.push(frame.ctrl);
            }
            self.stack.move_top(base, n);
        }
        self.cur = match self.frames.last_mut() {
            Some(f) => f as *mut Frame,
            None => core::ptr::null_mut(),
        };
    }

    /// Branch to the label `depth` levels out: keep the top `arity` values,
    /// truncate the stack to the label's height, unwind the ctrl stack.
    fn branch(&mut self, depth: u32) {
        let (height, arity, is_loop, start_pc, end_pc) = {
            let f = self.frames.last().unwrap();
            let c = f.ctrl[f.ctrl.len() - 1 - depth as usize];
            (c.height, c.arity as usize, c.is_loop, c.start_pc, c.end_pc)
        };
        self.stack.move_top(height, arity);
        let f = self.frames.last_mut().unwrap();
        let ci = f.ctrl.len() - 1 - depth as usize;
        if is_loop {
            f.ctrl.truncate(ci + 1);
            f.pc = start_pc;
        } else {
            f.ctrl.truncate(ci);
            f.pc = end_pc;
        }
    }

    fn run(&mut self) -> Result<Vec<Val>, Error> {
        while let Some(f) = self.frames.last() {
            let pc = f.pc;
            // Raw pointer to the current frame's Func instead of an Rc
            // clone per instruction: the Rc heap allocation is stable for
            // the whole iteration (call/branch keep the frame alive; ret
            // only runs when pc is out of range, before `instr` is taken).
            let code = Rc::as_ptr(&f.code);
            if pc >= unsafe { (*code).code.len() } {
                self.ret();
                continue;
            }
            // Dispatch on a reference — no Rc refcount bump and no Instr/Vec
            // copy per instruction. The hottest arms are handled inline here
            // to skip the exec_instr call and its second dispatch; everything
            // else goes through exec_instr.
            let instr = unsafe { &(&(*code).code)[pc] };
            match instr {
                Instr::LocalGet(i) => {
                    let i = *i as usize;
                    let f = self.frames.last_mut().unwrap();
                    f.pc = pc + 1;
                    let v = self.stack.slot(f.base + i);
                    self.push_val(v);
                }
                Instr::LocalSet(i) => {
                    let i = *i as usize;
                    let v = self.pop_val();
                    let f = self.frames.last_mut().unwrap();
                    f.pc = pc + 1;
                    let base = f.base;
                    self.stack.set_slot(base + i, v);
                }
                Instr::LocalTee(i) => {
                    let i = *i as usize;
                    let f = self.frames.last_mut().unwrap();
                    f.pc = pc + 1;
                    let v = self.stack.slot(self.stack.len() - 1);
                    self.stack.set_slot(f.base + i, v);
                }
                Instr::I32Const(v) => {
                    self.frames.last_mut().unwrap().pc = pc + 1;
                    self.push_i32(*v);
                }
                Instr::I64Const(v) => {
                    self.frames.last_mut().unwrap().pc = pc + 1;
                    self.push_i64(*v);
                }
                Instr::F32Const(b) => {
                    self.frames.last_mut().unwrap().pc = pc + 1;
                    self.push_f32(*b);
                }
                Instr::F64Const(b) => {
                    self.frames.last_mut().unwrap().pc = pc + 1;
                    self.push_f64(*b);
                }
                Instr::Drop => {
                    self.frames.last_mut().unwrap().pc = pc + 1;
                    self.pop_val();
                }
                Instr::BrIf { depth } => {
                    self.frames.last_mut().unwrap().pc = pc + 1;
                    if self.pop_i32() != 0 {
                        self.branch(*depth);
                    }
                }
                Instr::Num(op) => {
                    self.frames.last_mut().unwrap().pc = pc + 1;
                    self.exec_num(*op)?;
                }
                _ => {
                    self.frames.last_mut().unwrap().pc = pc + 1;
                    self.exec_instr(instr)?;
                }
            }
        }
        Ok(self.stack.take())
    }

    /// Current frame's instance; only instance-touching arms (memory/table/
    /// global/call) call this — hot numeric/local/branch arms never clone an Rc.
    fn cur_inst(&self) -> Rc<Instance> {
        self.frames.last().expect("frame").inst.clone()
    }

    fn exec_instr(&mut self, instr: &Instr) -> Result<(), Error> {
        // only br_table owns heap data; handle it by reference up front so the
        // main match can bind all other (Copy-payload) variants by value
        if let Instr::BrTable { targets, default } = instr {
            let i = self.pop_i32() as u32 as usize;
            let d = targets.get(i).copied().unwrap_or(*default);
            self.branch(d);
            return Ok(());
        }
        match *instr {
            Instr::BrTable { .. } => unreachable!("handled above"),
            Instr::Unreachable => return Err(Error::Trap(Trap::Unreachable)),
            Instr::Block { arity, end, params } => {
                let height = self.stack.len() - params as usize;
                self.frames.last_mut().unwrap().ctrl.push(Ctrl {
                    height,
                    arity,
                    end_pc: end as usize,
                    start_pc: 0,
                    is_loop: false,
                });
            }
            Instr::Loop { arity, .. } => {
                let height = self.stack.len() - arity as usize;
                // pc already points past the Loop marker: the body start
                let start = self.frames.last().unwrap().pc;
                self.frames.last_mut().unwrap().ctrl.push(Ctrl {
                    height,
                    arity,
                    end_pc: 0,
                    start_pc: start,
                    is_loop: true,
                });
            }
            Instr::If {
                arity,
                else_pc,
                end,
                params,
            } => {
                let cond = self.pop_i32();
                let height = self.stack.len() - params as usize;
                let f = self.frames.last_mut().unwrap();
                f.ctrl.push(Ctrl {
                    height,
                    arity,
                    end_pc: end as usize,
                    start_pc: 0,
                    is_loop: false,
                });
                if cond == 0 {
                    f.pc = else_pc as usize;
                }
            }
            Instr::Jmp { target } => {
                self.frames.last_mut().unwrap().pc = target as usize;
            }
            Instr::End => {
                let f = self.frames.last_mut().unwrap();
                if f.ctrl.len() > 1 {
                    f.ctrl.pop();
                }
            }
            Instr::Br { depth } => self.branch(depth),
            Instr::BrIf { depth } => {
                let c = self.pop_i32();
                if c != 0 {
                    self.branch(depth);
                }
            }
            Instr::Return => self.ret(),
            Instr::Call { func } => {
                let inst = self.cur_inst();
                self.call(inst, func)?;
            }
            Instr::CallIndirect { typeidx, table } => {
                let inst = self.cur_inst();
                let i = self.pop_i32() as u32 as usize;
                let func = {
                    let tables = inst.tables.borrow();
                    let tab = tables
                        .get(table as usize)
                        .ok_or(Error::Trap(Trap::OutOfBoundsTable))?;
                    match tab.elems.get(i) {
                        None => return Err(Error::Trap(Trap::UndefinedElement)),
                        Some(Val::FuncRef(Some(f))) => *f,
                        Some(_) => return Err(Error::Trap(Trap::UninitializedElement)),
                    }
                };
                // type check against the expected signature
                let want = &inst.module.types[typeidx as usize];
                let got = match &inst.funcs[func as usize] {
                    FuncInst::WASM { typeidx, .. } | FuncInst::Host { typeidx, .. } => {
                        &inst.module.types[*typeidx as usize]
                    }
                };
                if want != got {
                    return Err(Error::Trap(Trap::IndirectCallTypeMismatch));
                }
                self.call(inst, func)?;
            }
            Instr::Drop => {
                self.stack.pop();
            }
            Instr::Select => {
                let c = self.pop_i32();
                let b = self.stack.pop().unwrap();
                let a = self.stack.pop().unwrap();
                self.stack.push(if c != 0 { a } else { b });
            }
            Instr::LocalGet(i) => {
                let base = self.frames.last().unwrap().base;
                let v = self.stack.slot(base + i as usize);
                self.push_val(v);
            }
            Instr::LocalSet(i) => {
                let v = self.pop_val();
                let base = self.frames.last().unwrap().base;
                self.stack.set_slot(base + i as usize, v);
            }
            Instr::LocalTee(i) => {
                let s = &mut self.stack;
                let v = s.slot(s.len - 1);
                let base = self.frames.last().unwrap().base;
                s.set_slot(base + i as usize, v);
            }
            Instr::GlobalGet(i) => {
                let v = self.cur_inst().globals.borrow()[i as usize].val;
                self.stack.push(v);
            }
            Instr::GlobalSet(i) => {
                let v = self.stack.pop().unwrap();
                self.cur_inst().globals.borrow_mut()[i as usize].val = v;
            }
            Instr::TableGet(t) => {
                let inst = self.cur_inst();
                let i = self.pop_i32() as u32 as usize;
                let v = {
                    let tables = inst.tables.borrow();
                    let tab = tables
                        .get(t as usize)
                        .ok_or(Error::Trap(Trap::OutOfBoundsTable))?;
                    *tab.elems
                        .get(i)
                        .ok_or(Error::Trap(Trap::OutOfBoundsTable))?
                };
                self.stack.push(v);
            }
            Instr::TableSet(t) => {
                let inst = self.cur_inst();
                let v = self.stack.pop().unwrap();
                let i = self.pop_i32() as u32 as usize;
                let mut tables = inst.tables.borrow_mut();
                let tab = tables
                    .get_mut(t as usize)
                    .ok_or(Error::Trap(Trap::OutOfBoundsTable))?;
                if i >= tab.elems.len() {
                    return Err(Error::Trap(Trap::OutOfBoundsTable));
                }
                tab.elems[i] = v;
            }
            Instr::TableInit { elem, table } => {
                let inst = self.cur_inst();
                let n = self.pop_i32() as u32 as usize;
                let src = self.pop_i32() as u32 as usize;
                let dst = self.pop_i32() as u32 as usize;
                let elems = inst.elems.borrow();
                let seg = elems
                    .get(elem as usize)
                    .ok_or(Error::Trap(Trap::OutOfBoundsTable))?;
                if src + n > seg.len() {
                    return Err(Error::Trap(Trap::OutOfBoundsTable));
                }
                let mut tables = inst.tables.borrow_mut();
                let tab = tables
                    .get_mut(table as usize)
                    .ok_or(Error::Trap(Trap::OutOfBoundsTable))?;
                if dst + n > tab.elems.len() {
                    return Err(Error::Trap(Trap::OutOfBoundsTable));
                }
                tab.elems[dst..dst + n].copy_from_slice(&seg[src..src + n]);
            }
            Instr::ElemDrop(e) => {
                if let Some(seg) = self.cur_inst().elems.borrow_mut().get_mut(e as usize) {
                    seg.clear();
                }
            }
            Instr::TableCopy { dst, src } => {
                let inst = self.cur_inst();
                let n = self.pop_i32() as u32 as usize;
                let s = self.pop_i32() as u32 as usize;
                let d = self.pop_i32() as u32 as usize;
                if dst == src {
                    let mut tables = inst.tables.borrow_mut();
                    let tab = tables
                        .get_mut(dst as usize)
                        .ok_or(Error::Trap(Trap::OutOfBoundsTable))?;
                    if d + n > tab.elems.len() || s + n > tab.elems.len() {
                        return Err(Error::Trap(Trap::OutOfBoundsTable));
                    }
                    tab.elems.copy_within(s..s + n, d); // overlap-safe
                } else {
                    let vals: Vec<Val> = {
                        let tables = inst.tables.borrow();
                        let stab = tables
                            .get(src as usize)
                            .ok_or(Error::Trap(Trap::OutOfBoundsTable))?;
                        if s + n > stab.elems.len() {
                            return Err(Error::Trap(Trap::OutOfBoundsTable));
                        }
                        stab.elems[s..s + n].to_vec()
                    };
                    let mut tables = inst.tables.borrow_mut();
                    let dtab = tables
                        .get_mut(dst as usize)
                        .ok_or(Error::Trap(Trap::OutOfBoundsTable))?;
                    if d + n > dtab.elems.len() {
                        return Err(Error::Trap(Trap::OutOfBoundsTable));
                    }
                    dtab.elems[d..d + n].copy_from_slice(&vals);
                }
            }
            Instr::TableGrow(t) => {
                let inst = self.cur_inst();
                let n = self.pop_i32() as u32;
                let v = self.stack.pop().unwrap();
                let mut tables = inst.tables.borrow_mut();
                let tab = tables
                    .get_mut(t as usize)
                    .ok_or(Error::Trap(Trap::OutOfBoundsTable))?;
                let old = tab.elems.len() as u64;
                let new = old + n as u64;
                if new > MAX_TABLE_ENTRIES
                    || tab.max.is_some_and(|m| new > m)
                    || tab
                        .elems
                        .try_reserve(new as usize - tab.elems.len())
                        .is_err()
                {
                    self.push_i32(-1);
                } else {
                    tab.elems.resize(new as usize, v);
                    self.push_i32(old as i32);
                }
            }
            Instr::TableSize(t) => {
                let inst = self.cur_inst();
                let tables = inst.tables.borrow();
                let tab = tables
                    .get(t as usize)
                    .ok_or(Error::Trap(Trap::OutOfBoundsTable))?;
                self.push_i32(tab.elems.len() as i32);
            }
            Instr::TableFill(t) => {
                let inst = self.cur_inst();
                let n = self.pop_i32() as u32 as usize;
                let v = self.stack.pop().unwrap();
                let d = self.pop_i32() as u32 as usize;
                let mut tables = inst.tables.borrow_mut();
                let tab = tables
                    .get_mut(t as usize)
                    .ok_or(Error::Trap(Trap::OutOfBoundsTable))?;
                if d + n > tab.elems.len() {
                    return Err(Error::Trap(Trap::OutOfBoundsTable));
                }
                for e in &mut tab.elems[d..d + n] {
                    *e = v;
                }
            }
            Instr::Load {
                ty,
                size,
                signed,
                offset,
            } => {
                let addr = self.pop_i32() as u32 as u64;
                let ea = addr + offset;
                let end = ea + size as u64;
                // read straight from the memory slice — no intermediate Vec
                let v = {
                    let inst = &self.frames.last().unwrap().inst;
                    let mems = inst.mems.borrow();
                    let mem = mems.first().ok_or(Error::Trap(Trap::OutOfBoundsMemory))?;
                    if end > mem.data.len() as u64 {
                        return Err(Error::Trap(Trap::OutOfBoundsMemory));
                    }
                    let src = &mem.data[ea as usize..end as usize];
                    match ty {
                        ValType::I32 => {
                            let mut a = [0u8; 4];
                            a[..size as usize].copy_from_slice(src);
                            let raw = u32::from_le_bytes(a);
                            if signed && size < 4 {
                                let shift = 32 - size as u32 * 8;
                                Val::I32((raw << shift) as i32 >> shift)
                            } else {
                                Val::I32(raw as i32)
                            }
                        }
                        ValType::I64 => {
                            let mut a = [0u8; 8];
                            a[..size as usize].copy_from_slice(src);
                            let raw = u64::from_le_bytes(a);
                            if signed && size < 8 {
                                let shift = 64 - size as u32 * 8;
                                Val::I64((raw << shift) as i64 >> shift)
                            } else {
                                Val::I64(raw as i64)
                            }
                        }
                        ValType::F32 => {
                            let mut a = [0u8; 4];
                            a.copy_from_slice(src);
                            Val::F32(u32::from_le_bytes(a))
                        }
                        ValType::F64 => {
                            let mut a = [0u8; 8];
                            a.copy_from_slice(src);
                            Val::F64(u64::from_le_bytes(a))
                        }
                        _ => unreachable!("validated load type"),
                    }
                };
                self.stack.push(v);
            }
            Instr::Store { size, offset, .. } => {
                let v = self.stack.pop().unwrap();
                let addr = self.pop_i32() as u32 as u64;
                let ea = addr + offset;
                let end = ea + size as u64;
                // fixed 8-byte buffer, no Vec allocation per store
                let mut bytes = [0u8; 8];
                match v {
                    Val::I32(x) => bytes[..4].copy_from_slice(&(x as u32).to_le_bytes()),
                    Val::I64(x) => bytes[..8].copy_from_slice(&(x as u64).to_le_bytes()),
                    Val::F32(b) => bytes[..4].copy_from_slice(&b.to_le_bytes()),
                    Val::F64(b) => bytes[..8].copy_from_slice(&b.to_le_bytes()),
                    _ => unreachable!("validated store type"),
                }
                let inst = &self.frames.last().unwrap().inst;
                let mut mems = inst.mems.borrow_mut();
                let mem = mems
                    .first_mut()
                    .ok_or(Error::Trap(Trap::OutOfBoundsMemory))?;
                if end > mem.data.len() as u64 {
                    return Err(Error::Trap(Trap::OutOfBoundsMemory));
                }
                mem.data[ea as usize..end as usize].copy_from_slice(&bytes[..size as usize]);
            }
            Instr::MemorySize => {
                let inst = self.cur_inst();
                let mems = inst.mems.borrow();
                let mem = mems.first().ok_or(Error::Trap(Trap::OutOfBoundsMemory))?;
                self.push_i32(mem.size_pages() as i32);
            }
            Instr::MemoryGrow => {
                let inst = self.cur_inst();
                let delta = self.pop_i32() as u32;
                let old = {
                    let mut mems = inst.mems.borrow_mut();
                    let mem = mems
                        .first_mut()
                        .ok_or(Error::Trap(Trap::OutOfBoundsMemory))?;
                    mem.grow(delta)
                };
                if let Some(m) = inst.mems.borrow().first() {
                    inst.mem0_ptr.set(m.data.as_ptr() as *mut u8);
                    inst.mem0_len.set(m.data.len());
                }
                self.push_i32(old);
            }
            Instr::MemoryInit { data } => {
                let inst = self.cur_inst();
                let n = self.pop_i32() as u32 as usize;
                let src = self.pop_i32() as u32 as usize;
                let dst = self.pop_i32() as u32 as usize;
                let datas = inst.datas.borrow();
                let seg = datas
                    .get(data as usize)
                    .ok_or(Error::Trap(Trap::OutOfBoundsMemory))?;
                if src + n > seg.len() {
                    return Err(Error::Trap(Trap::OutOfBoundsMemory));
                }
                let mut mems = inst.mems.borrow_mut();
                let mem = mems
                    .first_mut()
                    .ok_or(Error::Trap(Trap::OutOfBoundsMemory))?;
                if dst + n > mem.data.len() {
                    return Err(Error::Trap(Trap::OutOfBoundsMemory));
                }
                mem.data[dst..dst + n].copy_from_slice(&seg[src..src + n]);
            }
            Instr::DataDrop(d) => {
                if let Some(seg) = self.cur_inst().datas.borrow_mut().get_mut(d as usize) {
                    seg.clear();
                }
            }
            Instr::MemoryCopy => {
                let inst = self.cur_inst();
                let n = self.pop_i32() as u32 as usize;
                let src = self.pop_i32() as u32 as usize;
                let dst = self.pop_i32() as u32 as usize;
                let mut mems = inst.mems.borrow_mut();
                let mem = mems
                    .first_mut()
                    .ok_or(Error::Trap(Trap::OutOfBoundsMemory))?;
                if src + n > mem.data.len() || dst + n > mem.data.len() {
                    return Err(Error::Trap(Trap::OutOfBoundsMemory));
                }
                mem.data.copy_within(src..src + n, dst);
            }
            Instr::MemoryFill => {
                let inst = self.cur_inst();
                let n = self.pop_i32() as u32 as usize;
                let v = self.stack.pop().unwrap();
                let dst = self.pop_i32() as u32 as usize;
                let byte = match v {
                    Val::I32(x) => x as u8,
                    Val::I64(x) => x as u8,
                    _ => unreachable!("validated fill value"),
                };
                let mut mems = inst.mems.borrow_mut();
                let mem = mems
                    .first_mut()
                    .ok_or(Error::Trap(Trap::OutOfBoundsMemory))?;
                if dst + n > mem.data.len() {
                    return Err(Error::Trap(Trap::OutOfBoundsMemory));
                }
                mem.data[dst..dst + n].fill(byte);
            }
            Instr::I32Const(v) => self.push_i32(v),
            Instr::I64Const(v) => self.push_i64(v),
            Instr::F32Const(v) => self.stack.push(Val::F32(v)),
            Instr::F64Const(v) => self.stack.push(Val::F64(v)),
            Instr::RefNull(r) => self.stack.push(Val::default(r.valtype())),
            Instr::RefIsNull => {
                let v = self.stack.pop().unwrap();
                self.push_i32(v.is_null() as i32);
            }
            Instr::RefFunc(f) => self.stack.push(Val::FuncRef(Some(f))),
            Instr::Num(op) => self.exec_num(op)?,
        }
        Ok(())
    }

    // Hot numeric paths read/write stack slots directly: validated code
    // guarantees the operand types and a deep-enough stack, so the Option
    // and bounds machinery of Stack::pop/push is skipped per operand.
    #[inline(always)]
    fn pop_val(&mut self) -> Val {
        let s = &mut self.stack;
        debug_assert!(s.len > 0);
        s.len -= 1;
        unsafe { *s.ptr.add(s.len) }
    }

    #[inline(always)]
    fn push_val(&mut self, v: Val) {
        let s = &mut self.stack;
        if s.len == s.cap {
            s.grow();
        }
        unsafe { *s.ptr.add(s.len) = v };
        s.len += 1;
    }

    #[inline(always)]
    fn pop_i32(&mut self) -> i32 {
        match self.pop_val() {
            Val::I32(v) => v,
            _ => unreachable!("i32 expected on stack"),
        }
    }

    #[inline(always)]
    fn push_i32(&mut self, v: i32) {
        self.push_val(Val::I32(v));
    }

    #[inline(always)]
    fn pop_i64(&mut self) -> i64 {
        match self.pop_val() {
            Val::I64(v) => v,
            _ => unreachable!("i64 expected on stack"),
        }
    }

    #[inline(always)]
    fn push_i64(&mut self, v: i64) {
        self.push_val(Val::I64(v));
    }

    #[inline(always)]
    fn pop_f32(&mut self) -> f32 {
        match self.pop_val() {
            Val::F32(b) => f32::from_bits(b),
            _ => unreachable!("f32 expected on stack"),
        }
    }

    #[inline(always)]
    fn push_f32(&mut self, b: u32) {
        self.push_val(Val::F32(b));
    }

    #[inline(always)]
    fn pop_f64(&mut self) -> f64 {
        match self.pop_val() {
            Val::F64(b) => f64::from_bits(b),
            _ => unreachable!("f64 expected on stack"),
        }
    }

    #[inline(always)]
    fn push_f64(&mut self, b: u64) {
        self.push_val(Val::F64(b));
    }

    /// Pop the top two i32 slots in one step (one len update instead of two).
    #[inline(always)]
    fn pop2_i32(&mut self) -> (i32, i32) {
        let s = &mut self.stack;
        debug_assert!(s.len >= 2);
        let n = s.len - 2;
        let (a, b) = match unsafe { (*s.ptr.add(n), *s.ptr.add(n + 1)) } {
            (Val::I32(a), Val::I32(b)) => (a, b),
            _ => unreachable!("i32 operands expected on stack"),
        };
        s.len = n;
        (a, b)
    }

    #[inline(always)]
    fn pop2_i64(&mut self) -> (i64, i64) {
        let s = &mut self.stack;
        debug_assert!(s.len >= 2);
        let n = s.len - 2;
        let (a, b) = match unsafe { (*s.ptr.add(n), *s.ptr.add(n + 1)) } {
            (Val::I64(a), Val::I64(b)) => (a, b),
            _ => unreachable!("i64 operands expected on stack"),
        };
        s.len = n;
        (a, b)
    }

    #[inline(always)]
    fn pop2_f32(&mut self) -> (f32, f32) {
        let s = &mut self.stack;
        debug_assert!(s.len >= 2);
        let n = s.len - 2;
        let (a, b) = match unsafe { (*s.ptr.add(n), *s.ptr.add(n + 1)) } {
            (Val::F32(a), Val::F32(b)) => (f32::from_bits(a), f32::from_bits(b)),
            _ => unreachable!("f32 operands expected on stack"),
        };
        s.len = n;
        (a, b)
    }

    #[inline(always)]
    fn pop2_f64(&mut self) -> (f64, f64) {
        let s = &mut self.stack;
        debug_assert!(s.len >= 2);
        let n = s.len - 2;
        let (a, b) = match unsafe { (*s.ptr.add(n), *s.ptr.add(n + 1)) } {
            (Val::F64(a), Val::F64(b)) => (f64::from_bits(a), f64::from_bits(b)),
            _ => unreachable!("f64 operands expected on stack"),
        };
        s.len = n;
        (a, b)
    }

    #[inline(always)]
    fn un_i32(&mut self, f: impl FnOnce(i32) -> i32) {
        let a = self.pop_i32();
        self.push_i32(f(a));
    }

    #[inline(always)]
    fn bin_i32(&mut self, f: impl FnOnce(i32, i32) -> i32) {
        let (a, b) = self.pop2_i32();
        self.push_i32(f(a, b));
    }

    #[inline(always)]
    fn rel_i32(&mut self, f: impl FnOnce(i32, i32) -> bool) {
        let (a, b) = self.pop2_i32();
        self.push_i32(f(a, b) as i32);
    }

    #[inline(always)]
    fn un_i64(&mut self, f: impl FnOnce(i64) -> i64) {
        let a = self.pop_i64();
        self.push_i64(f(a));
    }

    #[inline(always)]
    fn bin_i64(&mut self, f: impl FnOnce(i64, i64) -> i64) {
        let (a, b) = self.pop2_i64();
        self.push_i64(f(a, b));
    }

    #[inline(always)]
    fn rel_i64(&mut self, f: impl FnOnce(i64, i64) -> bool) {
        let (a, b) = self.pop2_i64();
        self.push_i32(f(a, b) as i32);
    }

    #[inline(always)]
    fn un_f32(&mut self, f: impl FnOnce(f32) -> f32) {
        let a = self.pop_f32();
        let r = f(a);
        self.push_f32(nan_f32(&[a.to_bits()], r));
    }

    #[inline(always)]
    fn bin_f32(&mut self, f: impl FnOnce(f32, f32) -> f32) {
        let (a, b) = self.pop2_f32();
        let r = f(a, b);
        self.push_f32(nan_f32(&[a.to_bits(), b.to_bits()], r));
    }

    #[inline(always)]
    fn rel_f32(&mut self, f: impl FnOnce(f32, f32) -> bool) {
        let (a, b) = self.pop2_f32();
        self.push_i32(f(a, b) as i32);
    }

    #[inline(always)]
    fn un_f64(&mut self, f: impl FnOnce(f64) -> f64) {
        let a = self.pop_f64();
        let r = f(a);
        self.push_f64(nan_f64(&[a.to_bits()], r));
    }

    #[inline(always)]
    fn bin_f64(&mut self, f: impl FnOnce(f64, f64) -> f64) {
        let (a, b) = self.pop2_f64();
        let r = f(a, b);
        self.push_f64(nan_f64(&[a.to_bits(), b.to_bits()], r));
    }

    #[inline(always)]
    fn rel_f64(&mut self, f: impl FnOnce(f64, f64) -> bool) {
        let (a, b) = self.pop2_f64();
        self.push_i32(f(a, b) as i32);
    }

    fn exec_num(&mut self, op: NumOp) -> Result<(), Error> {
        use NumOp::*;
        match op {
            // i32 relations
            I32Eqz => {
                let a = self.pop_i32();
                self.push_i32((a == 0) as i32);
            }
            I32Eq => self.rel_i32(|a, b| a == b),
            I32Ne => self.rel_i32(|a, b| a != b),
            I32LtS => self.rel_i32(|a, b| a < b),
            I32LtU => self.rel_i32(|a, b| (a as u32) < (b as u32)),
            I32GtS => self.rel_i32(|a, b| a > b),
            I32GtU => self.rel_i32(|a, b| (a as u32) > (b as u32)),
            I32LeS => self.rel_i32(|a, b| a <= b),
            I32LeU => self.rel_i32(|a, b| (a as u32) <= (b as u32)),
            I32GeS => self.rel_i32(|a, b| a >= b),
            I32GeU => self.rel_i32(|a, b| (a as u32) >= (b as u32)),
            // i64 relations
            I64Eqz => {
                let a = self.pop_i64();
                self.push_i32((a == 0) as i32);
            }
            I64Eq => self.rel_i64(|a, b| a == b),
            I64Ne => self.rel_i64(|a, b| a != b),
            I64LtS => self.rel_i64(|a, b| a < b),
            I64LtU => self.rel_i64(|a, b| (a as u64) < (b as u64)),
            I64GtS => self.rel_i64(|a, b| a > b),
            I64GtU => self.rel_i64(|a, b| (a as u64) > (b as u64)),
            I64LeS => self.rel_i64(|a, b| a <= b),
            I64LeU => self.rel_i64(|a, b| (a as u64) <= (b as u64)),
            I64GeS => self.rel_i64(|a, b| a >= b),
            I64GeU => self.rel_i64(|a, b| (a as u64) >= (b as u64)),
            // f32 relations
            F32Eq => self.rel_f32(|a, b| a == b),
            F32Ne => self.rel_f32(|a, b| a != b),
            F32Lt => self.rel_f32(|a, b| a < b),
            F32Gt => self.rel_f32(|a, b| a > b),
            F32Le => self.rel_f32(|a, b| a <= b),
            F32Ge => self.rel_f32(|a, b| a >= b),
            // f64 relations
            F64Eq => self.rel_f64(|a, b| a == b),
            F64Ne => self.rel_f64(|a, b| a != b),
            F64Lt => self.rel_f64(|a, b| a < b),
            F64Gt => self.rel_f64(|a, b| a > b),
            F64Le => self.rel_f64(|a, b| a <= b),
            F64Ge => self.rel_f64(|a, b| a >= b),
            // i32 unary/binary
            I32Clz => self.un_i32(|a| a.leading_zeros() as i32),
            I32Ctz => self.un_i32(|a| a.trailing_zeros() as i32),
            I32Popcnt => self.un_i32(|a| a.count_ones() as i32),
            I32Add => self.bin_i32(i32::wrapping_add),
            I32Sub => self.bin_i32(i32::wrapping_sub),
            I32Mul => self.bin_i32(i32::wrapping_mul),
            I32DivS => {
                let b = self.pop_i32();
                let a = self.pop_i32();
                if b == 0 {
                    return Err(Error::Trap(Trap::IntegerDivideByZero));
                }
                if a == i32::MIN && b == -1 {
                    return Err(Error::Trap(Trap::IntegerOverflow));
                }
                self.push_i32(a.wrapping_div(b));
            }
            I32DivU => {
                let b = self.pop_i32() as u32;
                let a = self.pop_i32() as u32;
                if b == 0 {
                    return Err(Error::Trap(Trap::IntegerDivideByZero));
                }
                self.push_i32((a / b) as i32);
            }
            I32RemS => {
                let b = self.pop_i32();
                let a = self.pop_i32();
                if b == 0 {
                    return Err(Error::Trap(Trap::IntegerDivideByZero));
                }
                self.push_i32(a.wrapping_rem(b));
            }
            I32RemU => {
                let b = self.pop_i32() as u32;
                let a = self.pop_i32() as u32;
                if b == 0 {
                    return Err(Error::Trap(Trap::IntegerDivideByZero));
                }
                self.push_i32((a % b) as i32);
            }
            I32And => self.bin_i32(|a, b| a & b),
            I32Or => self.bin_i32(|a, b| a | b),
            I32Xor => self.bin_i32(|a, b| a ^ b),
            I32Shl => self.bin_i32(|a, b| a.wrapping_shl(b as u32 & 31)),
            I32ShrS => self.bin_i32(|a, b| a.wrapping_shr(b as u32 & 31)),
            I32ShrU => self.bin_i32(|a, b| ((a as u32).wrapping_shr(b as u32 & 31)) as i32),
            I32Rotl => self.bin_i32(|a, b| a.rotate_left(b as u32 & 31)),
            I32Rotr => self.bin_i32(|a, b| a.rotate_right(b as u32 & 31)),
            // i64 unary/binary
            I64Clz => self.un_i64(|a| a.leading_zeros() as i64),
            I64Ctz => self.un_i64(|a| a.trailing_zeros() as i64),
            I64Popcnt => self.un_i64(|a| a.count_ones() as i64),
            I64Add => self.bin_i64(i64::wrapping_add),
            I64Sub => self.bin_i64(i64::wrapping_sub),
            I64Mul => self.bin_i64(i64::wrapping_mul),
            I64DivS => {
                let b = self.pop_i64();
                let a = self.pop_i64();
                if b == 0 {
                    return Err(Error::Trap(Trap::IntegerDivideByZero));
                }
                if a == i64::MIN && b == -1 {
                    return Err(Error::Trap(Trap::IntegerOverflow));
                }
                self.push_i64(a.wrapping_div(b));
            }
            I64DivU => {
                let b = self.pop_i64() as u64;
                let a = self.pop_i64() as u64;
                if b == 0 {
                    return Err(Error::Trap(Trap::IntegerDivideByZero));
                }
                self.push_i64((a / b) as i64);
            }
            I64RemS => {
                let b = self.pop_i64();
                let a = self.pop_i64();
                if b == 0 {
                    return Err(Error::Trap(Trap::IntegerDivideByZero));
                }
                self.push_i64(a.wrapping_rem(b));
            }
            I64RemU => {
                let b = self.pop_i64() as u64;
                let a = self.pop_i64() as u64;
                if b == 0 {
                    return Err(Error::Trap(Trap::IntegerDivideByZero));
                }
                self.push_i64((a % b) as i64);
            }
            I64And => self.bin_i64(|a, b| a & b),
            I64Or => self.bin_i64(|a, b| a | b),
            I64Xor => self.bin_i64(|a, b| a ^ b),
            I64Shl => self.bin_i64(|a, b| a.wrapping_shl(b as u32 & 63)),
            I64ShrS => self.bin_i64(|a, b| a.wrapping_shr(b as u32 & 63)),
            I64ShrU => self.bin_i64(|a, b| ((a as u64).wrapping_shr(b as u32 & 63)) as i64),
            I64Rotl => self.bin_i64(|a, b| a.rotate_left(b as u32 & 63)),
            I64Rotr => self.bin_i64(|a, b| a.rotate_right(b as u32 & 63)),
            // f32 unary/binary (abs/neg/copysign are BIT ops: no canonicalization)
            F32Abs => {
                let a = self.pop_f32().to_bits();
                self.push_f32(a & 0x7FFF_FFFF);
            }
            F32Neg => {
                let a = self.pop_f32().to_bits();
                self.push_f32(a ^ 0x8000_0000);
            }
            F32Ceil => self.un_f32(crate::math::f32_ceil),
            F32Floor => self.un_f32(crate::math::f32_floor),
            F32Trunc => self.un_f32(crate::math::f32_trunc),
            F32Nearest => self.un_f32(crate::math::f32_nearest),
            F32Sqrt => self.un_f32(crate::math::f32_sqrt),
            F32Add => self.bin_f32(|a, b| a + b),
            F32Sub => self.bin_f32(|a, b| a - b),
            F32Mul => self.bin_f32(|a, b| a * b),
            F32Div => self.bin_f32(|a, b| a / b),
            F32Min => self.bin_f32(f32_min),
            F32Max => self.bin_f32(f32_max),
            F32Copysign => {
                let b = self.pop_f32().to_bits();
                let a = self.pop_f32().to_bits();
                self.push_f32((a & 0x7FFF_FFFF) | (b & 0x8000_0000));
            }
            // f64 unary/binary
            F64Abs => {
                let a = self.pop_f64().to_bits();
                self.push_f64(a & 0x7FFF_FFFF_FFFF_FFFF);
            }
            F64Neg => {
                let a = self.pop_f64().to_bits();
                self.push_f64(a ^ 0x8000_0000_0000_0000);
            }
            F64Ceil => self.un_f64(crate::math::f64_ceil),
            F64Floor => self.un_f64(crate::math::f64_floor),
            F64Trunc => self.un_f64(crate::math::f64_trunc),
            F64Nearest => self.un_f64(crate::math::f64_nearest),
            F64Sqrt => self.un_f64(crate::math::f64_sqrt),
            F64Add => self.bin_f64(|a, b| a + b),
            F64Sub => self.bin_f64(|a, b| a - b),
            F64Mul => self.bin_f64(|a, b| a * b),
            F64Div => self.bin_f64(|a, b| a / b),
            F64Min => self.bin_f64(f64_min),
            F64Max => self.bin_f64(f64_max),
            F64Copysign => {
                let b = self.pop_f64().to_bits();
                let a = self.pop_f64().to_bits();
                self.push_f64((a & 0x7FFF_FFFF_FFFF_FFFF) | (b & 0x8000_0000_0000_0000));
            }
            // conversions
            I32WrapI64 => {
                let a = self.pop_i64();
                self.push_i32(a as i32);
            }
            I32TruncF32S => {
                let a = self.pop_f32();
                self.push_i32(trunc_f32(a, true, false)? as i32);
            }
            I32TruncF32U => {
                let a = self.pop_f32();
                self.push_i32(trunc_f32(a, false, false)? as i32);
            }
            I32TruncF64S => {
                let a = self.pop_f64();
                self.push_i32(trunc_f64(a, true, false)? as i32);
            }
            I32TruncF64U => {
                let a = self.pop_f64();
                self.push_i32(trunc_f64(a, false, false)? as i32);
            }
            I64ExtendI32S => {
                let a = self.pop_i32();
                self.push_i64(a as i64);
            }
            I64ExtendI32U => {
                let a = self.pop_i32();
                self.push_i64(a as u32 as i64);
            }
            I64TruncF32S => {
                let a = self.pop_f32();
                self.push_i64(trunc_f32(a, true, true)?);
            }
            I64TruncF32U => {
                let a = self.pop_f32();
                self.push_i64(trunc_f32(a, false, true)?);
            }
            I64TruncF64S => {
                let a = self.pop_f64();
                self.push_i64(trunc_f64(a, true, true)?);
            }
            I64TruncF64U => {
                let a = self.pop_f64();
                self.push_i64(trunc_f64(a, false, true)?);
            }
            F32ConvertI32S => {
                let a = self.pop_i32();
                self.push_f32((a as f32).to_bits());
            }
            F32ConvertI32U => {
                let a = self.pop_i32() as u32;
                self.push_f32((a as f32).to_bits());
            }
            F32ConvertI64S => {
                let a = self.pop_i64();
                self.push_f32((a as f32).to_bits());
            }
            F32ConvertI64U => {
                let a = self.pop_i64() as u64;
                self.push_f32((a as f32).to_bits());
            }
            F32DemoteF64 => {
                let a = self.pop_f64();
                if a.is_nan() {
                    // NaN propagation with payload truncation to f32 width
                    let bits = a.to_bits();
                    let sign = ((bits >> 63) as u32) << 31;
                    let payload = ((bits >> 29) as u32) & 0x007F_FFFF; // incl. f64 quiet -> f32 quiet
                    let b = if bits & F64_PAYLOAD != 0 {
                        sign | 0x7FC0_0000 | payload
                    } else {
                        sign | F32_CANONICAL
                    };
                    self.push_f32(b);
                } else {
                    self.push_f32((a as f32).to_bits());
                }
            }
            F64ConvertI32S => {
                let a = self.pop_i32();
                self.push_f64((a as f64).to_bits());
            }
            F64ConvertI32U => {
                let a = self.pop_i32() as u32;
                self.push_f64((a as f64).to_bits());
            }
            F64ConvertI64S => {
                let a = self.pop_i64();
                self.push_f64((a as f64).to_bits());
            }
            F64ConvertI64U => {
                let a = self.pop_i64() as u64;
                self.push_f64((a as f64).to_bits());
            }
            F64PromoteF32 => {
                let a = self.pop_f32();
                if a.is_nan() {
                    // exact NaN bit widening: sign<<63 | (exp+896)<<52 | payload<<29
                    let b = a.to_bits();
                    let sign = ((b >> 31) as u64) << 63;
                    let e = ((b >> 23) & 0xFF) as u64;
                    // exponent bias delta is 896, but inf/NaN (0xFF) map to 0x7FF
                    let exp = (if e == 0xFF { 0x7FF } else { e + 896 }) << 52;
                    let payload = ((b & 0x007F_FFFF) as u64) << 29;
                    // NaN (incl. signaling) promotes to a quiet arithmetic NaN
                    self.push_f64(sign | exp | payload | F64_QUIET);
                } else {
                    self.push_f64((a as f64).to_bits());
                }
            }
            I32ReinterpretF32 => {
                let a = self.pop_f32();
                self.push_i32(a.to_bits() as i32);
            }
            I64ReinterpretF64 => {
                let a = self.pop_f64();
                self.push_i64(a.to_bits() as i64);
            }
            F32ReinterpretI32 => {
                let a = self.pop_i32();
                self.push_f32(a as u32);
            }
            F64ReinterpretI64 => {
                let a = self.pop_i64();
                self.push_f64(a as u64);
            }
            // sign extension
            I32Extend8S => {
                let a = self.pop_i32();
                self.push_i32((a as i8) as i32);
            }
            I32Extend16S => {
                let a = self.pop_i32();
                self.push_i32((a as i16) as i32);
            }
            I64Extend8S => {
                let a = self.pop_i64();
                self.push_i64((a as i8) as i64);
            }
            I64Extend16S => {
                let a = self.pop_i64();
                self.push_i64((a as i16) as i64);
            }
            I64Extend32S => {
                let a = self.pop_i64();
                self.push_i64((a as i32) as i64);
            }
            // nontrapping saturating truncation
            I32TruncSatF32S => {
                let a = self.pop_f32();
                self.push_i32(trunc_sat_i32(crate::math::f32_trunc(a) as f64, true));
            }
            I32TruncSatF32U => {
                let a = self.pop_f32();
                self.push_i32(trunc_sat_i32(crate::math::f32_trunc(a) as f64, false));
            }
            I32TruncSatF64S => {
                let a = self.pop_f64();
                self.push_i32(trunc_sat_i32(crate::math::f64_trunc(a), true));
            }
            I32TruncSatF64U => {
                let a = self.pop_f64();
                self.push_i32(trunc_sat_i32(crate::math::f64_trunc(a), false));
            }
            I64TruncSatF32S => {
                let a = self.pop_f32();
                self.push_i64(trunc_sat_i64(crate::math::f32_trunc(a) as f64, true));
            }
            I64TruncSatF32U => {
                let a = self.pop_f32();
                self.push_i64(trunc_sat_i64(crate::math::f32_trunc(a) as f64, false));
            }
            I64TruncSatF64S => {
                let a = self.pop_f64();
                self.push_i64(trunc_sat_i64(crate::math::f64_trunc(a), true));
            }
            I64TruncSatF64U => {
                let a = self.pop_f64();
                self.push_i64(trunc_sat_i64(crate::math::f64_trunc(a), false));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;
    /// Pin the facts JIT-generated code relies on: Val is one 16-byte slot,
    /// discriminant at offset 0 (declaration order), payload at offset 8.
    #[test]
    fn val_slot_layout() {
        assert_eq!(core::mem::size_of::<Val>(), 16);
        // 32-bit payloads leave the upper half of the 8-byte slot as padding;
        // only the masked bits are part of the layout contract
        let cases = [
            (Val::I32(0x11223344), 0u64, 0x11223344u64, 0xFFFF_FFFF),
            (Val::I64(-2), 1, (-2i64) as u64, u64::MAX),
            (Val::F32(0xAABBCCDD), 2, 0xAABBCCDD, 0xFFFF_FFFF),
            (
                Val::F64(0x1122334455667788),
                3,
                0x1122334455667788,
                u64::MAX,
            ),
            (Val::ExternRef(9), 5, 9, u64::MAX),
        ];
        for (v, tag, payload, mask) in cases {
            let w: [u64; 2] = unsafe { core::mem::transmute(v) };
            assert_eq!(w[0] & 0xFFFF_FFFF, tag, "tag mismatch for {:?}", v);
            assert_eq!(w[1] & mask, payload, "payload mismatch for {:?}", v);
        }
        // reference slots are moved as opaque 16 bytes by JIT code; only the
        // tag is part of the contract
        for (v, tag) in [(Val::FuncRef(Some(7)), 4u64), (Val::FuncRef(None), 4)] {
            let w: [u64; 2] = unsafe { core::mem::transmute(v) };
            assert_eq!(w[0] & 0xFFFF_FFFF, tag);
        }
        assert_eq!(layout::VAL_SIZE, 16);
        assert_eq!(layout::VAL_PAYLOAD_OFF, 8);
        assert_eq!(core::mem::size_of::<Global>(), 24);
        assert_eq!(layout::GLOBAL_VAL, 0);
    }
}
