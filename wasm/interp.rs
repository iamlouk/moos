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
    ConstExpr, ConstOp, ElemInit, ExportKind, GlobalType, ImportDesc, Limits, MemType, Module,
    RefType, TableType, ValType,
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
    pub const MEM_VIEW_PTR: usize = core::mem::offset_of!(super::MemView, ptr);
    pub const MEM_VIEW_LEN: usize = core::mem::offset_of!(super::MemView, len);
    pub const GLOBAL_VAL: usize = core::mem::offset_of!(super::Global, val);
    /// stride between entries of the `globals_ptr` array (one pointer each)
    pub const GLOBAL_PTR_SIZE: usize = core::mem::size_of::<*mut super::Global>();
}

// Float semantics (spec NaN propagation + toward-zero truncation)

const F32_QUIET: u32 = 0x0040_0000;
const F32_PAYLOAD: u32 = 0x003F_FFFF;
const F32_CANONICAL: u32 = 0x7FC0_0000;
const F64_QUIET: u64 = 0x0008_0000_0000_0000;
const F64_PAYLOAD: u64 = 0x0007_FFFF_FFFF_FFFF;
const F64_CANONICAL: u64 = 0x7FF8_0000_0000_0000;

macro_rules! float_width {
    ($f:ty, $u:ty, $nan:ident, $min:ident, $max:ident, $quiet:expr, $payload:expr, $canonical:expr) => {
        /// Arithmetic float result NaN rule: an arithmetic-NaN input donates its
        /// quieted payload, else canonical NaN (bit-ops abs/neg/copysign skip this).
        fn $nan(inputs: &[$u], out: $f) -> $u {
            if !out.is_nan() {
                return out.to_bits();
            }
            for &b in inputs {
                if <$f>::from_bits(b).is_nan() && b & ($payload as $u) != 0 {
                    return b | ($quiet as $u);
                }
            }
            $canonical as $u
        }

        /// Wasm min/max: a NaN operand yields NaN (Rust returns the other
        /// operand), min(+0,-0) = -0 and max(+0,-0) = +0.
        fn $min(a: $f, b: $f) -> $f {
            if a.is_nan() || b.is_nan() {
                return <$f>::from_bits($canonical as $u);
            }
            if a == b {
                return if a.is_sign_negative() { a } else { b };
            }
            a.min(b)
        }

        fn $max(a: $f, b: $f) -> $f {
            if a.is_nan() || b.is_nan() {
                return <$f>::from_bits($canonical as $u);
            }
            if a == b {
                return if a.is_sign_negative() { b } else { a };
            }
            a.max(b)
        }
    };
}

float_width!(
    f32,
    u32,
    nan_f32,
    f32_min,
    f32_max,
    F32_QUIET,
    F32_PAYLOAD,
    F32_CANONICAL
);
float_width!(
    f64,
    u64,
    nan_f64,
    f64_min,
    f64_max,
    F64_QUIET,
    F64_PAYLOAD,
    F64_CANONICAL
);

/// Non-saturating float->int conversion bounds as f64 (2^31, 2^32, 2^63,
/// 2^64); trunc is toward zero, so -0.9 is in range for the unsigned forms.
const I32_MIN_F: f64 = -2147483648.0;
const I32_LIMIT_F: f64 = 2147483648.0;
const U32_LIMIT_F: f64 = 4294967296.0;
const I64_MIN_F: f64 = -9223372036854775808.0;
const I64_LIMIT_F: f64 = 9223372036854775808.0;
const U64_LIMIT_F: f64 = 18446744073709551616.0;

/// Wasm float->int truncation of `x` to i32 or i64 (zero-extended into the
/// i64 result for the unsigned forms); `wide` selects i64, `signed` the sign.
fn trunc_to_int(x: f64, signed: bool, wide: bool) -> Result<i64, Trap> {
    if x.is_nan() {
        return Err(Trap::InvalidConversionToInteger);
    }
    let t = crate::math::f64_trunc(x);
    let (lo, hi) = match (wide, signed) {
        (false, true) => (I32_MIN_F, I32_LIMIT_F),
        (false, false) => (0.0, U32_LIMIT_F),
        (true, true) => (I64_MIN_F, I64_LIMIT_F),
        (true, false) => (0.0, U64_LIMIT_F),
    };
    if t < lo || t >= hi {
        return Err(Trap::IntegerOverflow);
    }
    Ok(match (wide, signed) {
        (false, true) => t as i32 as i64,
        (false, false) => t as u32 as i32 as i64,
        (true, true) => t as i64,
        (true, false) => t as u64 as i64,
    })
}

/// Saturating (nontrapping) variants: NaN -> 0, out-of-range clamps.
fn trunc_sat_to_int(x: f64, signed: bool, wide: bool) -> i64 {
    let t = crate::math::f64_trunc(x);
    match (wide, signed) {
        (false, true) if t < I32_MIN_F => i32::MIN as i64,
        (false, true) if t >= I32_LIMIT_F => i32::MAX as i64,
        (false, true) => t as i32 as i64,
        (false, false) if t < 0.0 => 0,
        (false, false) if t >= U32_LIMIT_F => u32::MAX as i32 as i64,
        (false, false) => t as u32 as i32 as i64,
        (true, true) if t < I64_MIN_F => i64::MIN,
        (true, true) if t >= I64_LIMIT_F => i64::MAX,
        (true, true) => t as i64,
        (true, false) if t < 0.0 => 0,
        (true, false) if t >= U64_LIMIT_F => u64::MAX as i64,
        (true, false) => t as u64 as i64,
    }
}

/// Stable view of a memory's data buffer. JIT code reaches mems[0] through
/// `Instance::mem0_ptr` -> this view, so a memory shared via a table/memory
/// import sees grows done by any sharing instance without cache updates.
#[repr(C)]
pub struct MemView {
    pub ptr: *mut u8,
    pub len: usize,
}

#[repr(C)]
pub struct Memory {
    /// first field: `mem0_ptr` points here (stable while the Rc lives)
    pub view: MemView,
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
        let view = MemView {
            ptr: data.as_ptr() as *mut u8,
            len: data.len(),
        };
        Ok(Memory { view, data, max })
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
        self.view.ptr = self.data.as_ptr() as *mut u8;
        self.view.len = self.data.len();
        old as i32
    }
}

/// One table entry. `owner` is the instance whose funcidx a funcref entry
/// refers to — entries written through an imported (shared) table keep the
/// storing instance, so call_indirect dispatches to the right instance.
#[derive(Clone)]
pub struct TableElem {
    pub val: Val,
    pub owner: Option<Rc<Instance>>,
}

/// Wrap a value stored into `owner`'s table: funcrefs become owner-relative.
pub(crate) fn table_elem(val: Val, owner: &Rc<Instance>) -> TableElem {
    TableElem {
        val,
        owner: match val {
            Val::FuncRef(Some(_)) => Some(owner.clone()),
            _ => None,
        },
    }
}

/// Table entry for a const-expr result: a funcref from `global.get i` keeps
/// the imported global's origin instance (not the instantiating one).
fn const_elem(val: Val, expr: &ConstExpr, inst: &Rc<Instance>) -> TableElem {
    let owner = match (val, &expr.0[..]) {
        (Val::FuncRef(Some(_)), [ConstOp::GlobalGet(i)]) => inst.globals.borrow()[*i as usize]
            .owner
            .borrow()
            .clone()
            .unwrap_or_else(|| inst.clone()),
        (Val::FuncRef(Some(_)), _) => inst.clone(),
        _ => return TableElem { val, owner: None },
    };
    TableElem {
        val,
        owner: Some(owner),
    }
}

pub struct Table {
    pub elems: Vec<TableElem>,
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
        elems.resize_with(ty.limits.min as usize, || TableElem {
            val: null,
            owner: None,
        });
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
/// Shared across instances on a global import (the Rc is aliased), so the
/// val lives in a Cell and mutation is visible to every sharing instance.
/// `owner` records which instance a funcref value belongs to (a funcref
/// read out of an imported global keeps its origin, e.g. for elem inits).
#[repr(C)]
pub struct Global {
    pub val: core::cell::Cell<Val>,
    pub mutable: bool,
    pub owner: RefCell<Option<Rc<Instance>>>,
}

pub struct Instance {
    pub module: Rc<Module>,
    /// imported functions first
    pub funcs: Vec<FuncInst>,
    /// tables/mems/globals are Rc'd so an import aliases the source's object
    pub tables: RefCell<Vec<Rc<RefCell<Table>>>>,
    pub mems: RefCell<Vec<Rc<RefCell<Memory>>>>,
    pub globals: RefCell<Vec<Rc<Global>>>,
    /// elem segments (TableElem keeps each funcref's origin instance);
    /// dropped segments are empty
    pub elems: RefCell<Vec<Vec<TableElem>>>,
    /// data segments; dropped segments are empty
    pub datas: RefCell<Vec<Vec<u8>>>,
    // raw caches for JIT code, set at instantiation (buffers never resized)
    /// backing buffer of `globals_ptr` (keeps the pointer array alive)
    pub globals_raw: Vec<*mut Global>,
    /// buffer of `*mut Global` (one per global; the Rc target is stable)
    pub globals_ptr: *mut *mut Global,
    /// mems[0] as a MemView pointer (grows by any sharing instance are
    /// visible through it); Cell so the cache can be set through a shared
    /// &Instance
    pub mem0_ptr: core::cell::Cell<*mut u8>,
    /// byte offset of the framebuffer region in mems[0] (FB_NONE = unmapped)
    pub fb_off: core::cell::Cell<u32>,
}

// Store: resident instances + the module-name registry (wast `register`)

/// spectest module constants: `(table 10 20 funcref)`, `(memory 1 2)`.
const SPECTEST_TABLE_MIN: u64 = 10;
const SPECTEST_TABLE_MAX: u64 = 20;
const SPECTEST_MEM_MIN: u64 = 1;
const SPECTEST_MEM_MAX: u64 = 2;

pub struct Store {
    instances: Vec<(String, Rc<Instance>)>,
    registered: HashMap<Rc<str>, Rc<Instance>>,
    wasi: Option<crate::wasi::SharedBackend>,
    /// shared spectest table/memory (one per store, like the spec's single
    /// spectest instance): every spectest table/memory import aliases them
    spectest_table: RefCell<Option<Rc<RefCell<Table>>>>,
    spectest_mem: RefCell<Option<Rc<RefCell<Memory>>>>,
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
            spectest_table: RefCell::new(None),
            spectest_mem: RefCell::new(None),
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
        let (n_imp_funcs, n_imp_tables, _, _) = module.import_counts();
        let mut funcs: Vec<FuncInst> = Vec::new();
        let mut globals: Vec<Rc<Global>> = Vec::new();
        let mut mems: Vec<Rc<RefCell<Memory>>> = Vec::new();
        let mut tables: Vec<Rc<RefCell<Table>>> = Vec::new();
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
                    globals.push(self.resolve_global_import(&imp.module, &imp.name, gt)?);
                }
                ImportDesc::Mem(mt) => {
                    Self::check_mem_min(mt.limits.min)?;
                    mems.push(self.resolve_mem_import(&imp.module, &imp.name, mt)?);
                }
                ImportDesc::Table(tt) => {
                    Self::check_table_min(tt.limits.min)?;
                    tables.push(self.resolve_table_import(&imp.module, &imp.name, tt)?);
                }
            }
        }
        // module.mems/funcs/globals/tables hold only DEFINED entries
        // (imports live in module.imports); funcs[] here is module-wide
        for mt in &module.mems {
            Self::check_mem_min(mt.limits.min)?;
            mems.push(Rc::new(RefCell::new(Memory::new(
                mt.limits.min,
                mt.limits.max,
            )?)));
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
            tables.push(Rc::new(RefCell::new(Table::new(t)?)));
        }
        let n_imp_globals = module.import_counts().3 as usize;
        for g in &module.globals {
            let v = eval_const(&g.init, &globals)?;
            globals.push(Rc::new(Global {
                val: core::cell::Cell::new(v),
                mutable: g.ty.mutable,
                // defined globals are created here; funcrefs in them are
                // owned by this instance (set below once `inst` exists)
                owner: RefCell::new(None),
            }));
        }
        // raw pointer array the JIT indexes globals through (stable: the Vec
        // and the Rc targets never move after instantiation)
        let mut globals_raw: Vec<*mut Global> = globals
            .iter()
            .map(|g| Rc::as_ptr(g) as *mut Global)
            .collect();
        let globals_ptr = globals_raw.as_mut_ptr();
        // point at the Memory inside the Rc<RefCell<_>> (view is its first
        // field); the heap allocation is stable for the Rc's lifetime
        let mem0_ptr = match mems.first() {
            Some(m) => {
                let m = m.borrow();
                &*m as *const Memory as *mut u8
            }
            None => core::ptr::null_mut(),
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
            fb_off: core::cell::Cell::new(FB_NONE),
            globals_raw,
        });
        // JIT compile first: inst must still be uniquely owned here (the
        // owner tags below clone it)
        if self.use_jit {
            let inst_mut = Rc::get_mut(&mut inst).expect("fresh instance");
            crate::jit::compile_module(self, inst_mut)?;
        }
        // defined globals' funcrefs (ref.func inits) are owned by this inst
        for g in inst.globals.borrow()[n_imp_globals..].iter() {
            *g.owner.borrow_mut() = Some(inst.clone());
        }
        // table inline-init exprs see only imported globals (the table
        // section precedes the global section); fill after inst exists so
        // funcref entries get the right owner
        for (i, t) in module.tables.iter().enumerate() {
            if let Some(init) = &t.init {
                let v = eval_const(init, &inst.globals.borrow())?;
                let e = const_elem(v, init, &inst);
                inst.tables.borrow()[n_imp_tables as usize + i]
                    .borrow_mut()
                    .elems
                    .fill(e);
            }
        }
        // active elem/data segments: bounds-checked and applied, then
        // implicitly dropped per spec
        self.init_elems(&inst)?;
        self.init_datas(&inst)?;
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

    /// spectest globals have the spec-interpreter default values; a global
    /// import from a registered module aliases the exported global (the
    /// same Rc, so mutation is shared); anything unresolved is a zero global.
    fn resolve_global_import(
        &self,
        module: &str,
        name: &str,
        gt: &GlobalType,
    ) -> Result<Rc<Global>, Error> {
        if let Some(src) = self.registered.get(module) {
            if let Some(e) = src.module.find_export(name) {
                if e.kind == ExportKind::Global {
                    let exp_ty = module_global_type(&src.module, e.idx)
                        .ok_or_else(|| Error::Host("bad global export index".into()))?;
                    if gt.val == exp_ty.val && gt.mutable == exp_ty.mutable {
                        return Ok(src.globals.borrow()[e.idx as usize].clone());
                    }
                    return Err(Error::Host(alloc::format!(
                        "incompatible import type for \"{}\".\"{}\"",
                        module,
                        name
                    )));
                }
            }
        }
        let v = if module == "spectest" {
            match (name, gt.val) {
                ("global_i32", ValType::I32) => Val::I32(666),
                ("global_i64", ValType::I64) => Val::I64(666),
                ("global_f32", ValType::F32) => Val::F32(1143383654), // 666.6f
                ("global_f64", ValType::F64) => Val::F64(4649074691427585229), // 666.6
                _ => Val::default(gt.val),
            }
        } else {
            Val::default(gt.val)
        };
        Ok(Rc::new(Global {
            val: core::cell::Cell::new(v),
            mutable: gt.mutable,
            owner: RefCell::new(None),
        }))
    }

    /// Table import -> the registered instance's same-typed exported table
    /// (aliased, not copied: grow/set by one side are visible to the other),
    /// the shared spectest table, or a fresh table (unresolved imports never
    /// fail linking, matching the func-import policy).
    fn resolve_table_import(
        &self,
        module: &str,
        name: &str,
        tt: &TableType,
    ) -> Result<Rc<RefCell<Table>>, Error> {
        if module == "spectest" && name == "table" {
            let mut slot = self.spectest_table.borrow_mut();
            let tab = match slot.as_ref() {
                Some(t) => t.clone(),
                None => {
                    let t = Rc::new(RefCell::new(Table::new(&TableType {
                        elem: RefType::Func,
                        limits: Limits {
                            min: SPECTEST_TABLE_MIN,
                            max: Some(SPECTEST_TABLE_MAX),
                        },
                        init: None,
                    })?));
                    *slot = Some(t.clone());
                    t
                }
            };
            drop(slot);
            let ok = {
                let t = tab.borrow();
                tt.elem == t.elem && limits_match(&tt.limits, t.elems.len() as u64, t.max)
            };
            if !ok {
                return Err(incompatible_import(module, name));
            }
            return Ok(tab);
        }
        if let Some(src) = self.registered.get(module) {
            if let Some(e) = src.module.find_export(name) {
                if e.kind == ExportKind::Table {
                    let tab = src.tables.borrow()[e.idx as usize].clone();
                    let ok = {
                        let t = tab.borrow();
                        let (elem, _) = module_table_type(&src.module, e.idx)
                            .ok_or_else(|| Error::Host("bad table export index".into()))?;
                        tt.elem == elem
                            && tt.elem == t.elem
                            && limits_match(&tt.limits, t.elems.len() as u64, t.max)
                    };
                    if !ok {
                        return Err(incompatible_import(module, name));
                    }
                    return Ok(tab);
                }
            }
        }
        Ok(Rc::new(RefCell::new(Table::new(tt)?)))
    }

    /// Memory import -> the registered instance's compatible exported memory
    /// (aliased), the shared spectest memory, or a fresh memory.
    fn resolve_mem_import(
        &self,
        module: &str,
        name: &str,
        mt: &MemType,
    ) -> Result<Rc<RefCell<Memory>>, Error> {
        if module == "spectest" && name == "memory" {
            let mut slot = self.spectest_mem.borrow_mut();
            let mem = match slot.as_ref() {
                Some(m) => m.clone(),
                None => {
                    let m = Rc::new(RefCell::new(Memory::new(
                        SPECTEST_MEM_MIN,
                        Some(SPECTEST_MEM_MAX),
                    )?));
                    *slot = Some(m.clone());
                    m
                }
            };
            drop(slot);
            let ok = {
                let m = mem.borrow();
                limits_match(&mt.limits, m.size_pages() as u64, m.max)
            };
            if !ok {
                return Err(incompatible_import(module, name));
            }
            return Ok(mem);
        }
        if let Some(src) = self.registered.get(module) {
            if let Some(e) = src.module.find_export(name) {
                if e.kind == ExportKind::Mem {
                    let mem = src.mems.borrow()[e.idx as usize].clone();
                    let ok = {
                        let m = mem.borrow();
                        limits_match(&mt.limits, m.size_pages() as u64, m.max)
                    };
                    if !ok {
                        return Err(incompatible_import(module, name));
                    }
                    return Ok(mem);
                }
            }
        }
        Ok(Rc::new(RefCell::new(Memory::new(
            mt.limits.min,
            mt.limits.max,
        )?)))
    }

    fn init_elems(&self, inst: &Rc<Instance>) -> Result<(), Error> {
        let mut elems: Vec<Vec<TableElem>> = Vec::new();
        for seg in &inst.module.elems {
            let mut vals: Vec<TableElem> = Vec::with_capacity(seg.init.len());
            for init in &seg.init {
                match init {
                    ElemInit::Func(f) => vals.push(table_elem(Val::FuncRef(Some(*f)), inst)),
                    ElemInit::Expr(e) => {
                        let v = eval_const(e, &inst.globals.borrow())?;
                        vals.push(const_elem(v, e, inst));
                    }
                }
            }
            // active AND declarative (flags 3/7) segments drop at instantiation
            let declarative = matches!(seg.flags, 3 | 7);
            if let Some(offset_expr) = &seg.offset {
                let offset = eval_const(offset_expr, &inst.globals.borrow())?;
                let off = match offset {
                    Val::I32(v) => v as u32 as u64,
                    _ => unreachable!("validated elem offset"),
                };
                let tables = inst.tables.borrow();
                let table = tables
                    .get(seg.tableidx as usize)
                    .ok_or(Error::Trap(Trap::OutOfBoundsTable))?
                    .clone();
                drop(tables);
                let mut table = table.borrow_mut();
                let end = off + vals.len() as u64;
                if end > table.elems.len() as u64 {
                    return Err(Error::Trap(Trap::OutOfBoundsTable));
                }
                for (i, v) in vals.iter().enumerate() {
                    table.elems[off as usize + i] = v.clone();
                }
                elems.push(Vec::new()); // implicit elem.drop
            } else if declarative {
                elems.push(Vec::new()); // declarative segments drop too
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
                let mems = inst.mems.borrow();
                let mem = mems
                    .first()
                    .ok_or(Error::Trap(Trap::OutOfBoundsMemory))?
                    .clone();
                drop(mems);
                let mut mem = mem.borrow_mut();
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
        Ok(inst.globals.borrow()[e.idx as usize].val.get())
    }

    pub fn set_global_export(&self, inst: &Rc<Instance>, name: &str, v: Val) -> Result<(), Error> {
        let e = inst
            .module
            .find_export(name)
            .ok_or_else(|| Error::Host(alloc::format!("unknown export '{}'", name)))?;
        if e.kind != ExportKind::Global {
            return Err(Error::Host(alloc::format!("'{}' is not a global", name)));
        }
        let globals = inst.globals.borrow();
        let g = &globals[e.idx as usize];
        if !g.mutable {
            return Err(Error::Host(alloc::format!(
                "global '{}' is immutable",
                name
            )));
        }
        if g.val.get().ty() != v.ty() {
            return Err(Error::Host(alloc::format!(
                "global '{}' type mismatch",
                name
            )));
        }
        g.val.set(v);
        Ok(())
    }
}

/// Import limits match an export whose current size is `exp_min` and whose
/// declared max is `exp_max`: spec rule is exp.min >= imp.min, and imp.max
/// absent always matches, otherwise exp.max must exist and be <= imp.max.
fn limits_match(imp: &Limits, exp_min: u64, exp_max: Option<u64>) -> bool {
    exp_min >= imp.min
        && match imp.max {
            None => true,
            Some(m) => exp_max.is_some_and(|e| e <= m),
        }
}

fn incompatible_import(module: &str, name: &str) -> Error {
    Error::Host(alloc::format!(
        "incompatible import type for \"{}\".\"{}\"",
        module,
        name
    ))
}

/// Declared (module-wide, imports first) table/mem/global type at `idx`.
fn module_table_type(m: &Module, idx: u32) -> Option<(RefType, Limits)> {
    let n_it = m.import_counts().1;
    if idx < n_it {
        m.imports
            .iter()
            .filter_map(|i| match &i.desc {
                ImportDesc::Table(t) => Some((t.elem, t.limits)),
                _ => None,
            })
            .nth(idx as usize)
    } else {
        m.tables
            .get((idx - n_it) as usize)
            .map(|t| (t.elem, t.limits))
    }
}

fn module_global_type(m: &Module, idx: u32) -> Option<GlobalType> {
    let n_ig = m.import_counts().3;
    if idx < n_ig {
        m.imports
            .iter()
            .filter_map(|i| match &i.desc {
                ImportDesc::Global(t) => Some(*t),
                _ => None,
            })
            .nth(idx as usize)
    } else {
        m.globals.get((idx - n_ig) as usize).map(|g| g.ty)
    }
}

/// mems[0] as a shared handle (clone the Rc so the outer borrow drops).
fn mem0(inst: &Rc<Instance>) -> Result<Rc<RefCell<Memory>>, Error> {
    inst.mems
        .borrow()
        .first()
        .cloned()
        .ok_or(Error::Trap(Trap::OutOfBoundsMemory))
}

/// Resolve a call_indirect target: the entry's owning instance (a shared
/// imported table stores funcrefs of whichever instance wrote them) plus
/// the func index, type-checked against the caller's expected type.
pub(crate) fn call_indirect_target(
    inst: &Rc<Instance>,
    table: u32,
    typeidx: u32,
    i: usize,
) -> Result<(Rc<Instance>, u32), Trap> {
    let tables = inst.tables.borrow();
    let tab = tables.get(table as usize).ok_or(Trap::OutOfBoundsTable)?;
    let tab = tab.borrow();
    let e = match tab.elems.get(i) {
        None => return Err(Trap::UndefinedElement),
        Some(e) => e.clone(),
    };
    let func = match e.val {
        Val::FuncRef(Some(f)) => f,
        _ => return Err(Trap::UninitializedElement),
    };
    let owner = e.owner.clone().unwrap_or_else(|| inst.clone());
    let want = &inst.module.types[typeidx as usize];
    let got = match &owner.funcs[func as usize] {
        FuncInst::WASM { typeidx, .. } | FuncInst::Host { typeidx, .. } => {
            &owner.module.types[*typeidx as usize]
        }
    };
    if want != got {
        return Err(Trap::IndirectCallTypeMismatch);
    }
    Ok((owner, func))
}

/// Evaluate a constant expression (global/elem/data offsets, elem entries).
/// `global.get` may only reference imported globals (validation guarantees).
fn eval_const(expr: &ConstExpr, globals: &[Rc<Global>]) -> Result<Val, Error> {
    let mut stack: Vec<Val> = Vec::new();
    for op in &expr.0 {
        match op {
            ConstOp::I32Const(v) => stack.push(Val::I32(*v)),
            ConstOp::I64Const(v) => stack.push(Val::I64(*v)),
            ConstOp::F32Const(v) => stack.push(Val::F32(*v)),
            ConstOp::F64Const(v) => stack.push(Val::F64(*v)),
            ConstOp::GlobalGet(i) => stack.push(globals[*i as usize].val.get()),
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

    pub(crate) fn exec_pub(&mut self, _inst: &Rc<Instance>, instr: Instr) -> Result<(), Error> {
        // exec_instr reads the instance from the frame, so the hot loop needs
        // no Rc clone per instruction
        self.exec_instr(&instr)
    }
}

impl Vm {
    fn call(&mut self, inst: Rc<Instance>, func: u32) -> Result<(), Error> {
        match self.resolve(inst.clone(), func)? {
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

    /// Follow re-export links to the function that actually runs. `seen`
    /// stays allocation-free until a link is actually followed, and a link
    /// chain that revisits an (instance, func) pair is a cycle, not a call.
    fn resolve(&self, mut inst: Rc<Instance>, mut func: u32) -> Result<CallTarget, Error> {
        let mut seen: Vec<(usize, u32)> = Vec::new();
        loop {
            match inst.funcs[func as usize].clone() {
                FuncInst::WASM { .. } => return Ok(CallTarget::WASM(inst, func)),
                FuncInst::Host { host, typeidx } => match host {
                    HostFunc::Link { inst: t, func: f } => {
                        let hop = (Rc::as_ptr(&t) as usize, f);
                        if seen.contains(&hop) {
                            return Err(Error::Host("cyclic import link".into()));
                        }
                        seen.push(hop);
                        inst = t;
                        func = f;
                    }
                    leaf => {
                        let ty = &inst.module.types[typeidx as usize];
                        return Ok(CallTarget::Host(leaf, ty.params.len(), ty.results.clone()));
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
                let (owner, func) =
                    call_indirect_target(&inst, table, typeidx, i).map_err(Error::Trap)?;
                self.call(owner, func)?;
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
                let v = self.cur_inst().globals.borrow()[i as usize].val.get();
                self.stack.push(v);
            }
            Instr::GlobalSet(i) => {
                let v = self.stack.pop().unwrap();
                let inst = self.cur_inst();
                let g = &inst.globals.borrow()[i as usize];
                g.val.set(v);
                // a funcref stored at runtime belongs to the storing instance
                *g.owner.borrow_mut() = match v {
                    Val::FuncRef(Some(_)) => Some(inst.clone()),
                    Val::FuncRef(None) => None,
                    _ => g.owner.borrow().clone(),
                };
            }
            Instr::TableGet(t) => {
                let inst = self.cur_inst();
                let i = self.pop_i32() as u32 as usize;
                let v = {
                    let tables = inst.tables.borrow();
                    let tab = tables
                        .get(t as usize)
                        .ok_or(Error::Trap(Trap::OutOfBoundsTable))?
                        .clone();
                    drop(tables);
                    let t = tab.borrow();
                    t.elems
                        .get(i)
                        .ok_or(Error::Trap(Trap::OutOfBoundsTable))?
                        .val
                };
                self.stack.push(v);
            }
            Instr::TableSet(t) => {
                let inst = self.cur_inst();
                let v = self.stack.pop().unwrap();
                let i = self.pop_i32() as u32 as usize;
                let tables = inst.tables.borrow();
                let tab = tables
                    .get(t as usize)
                    .ok_or(Error::Trap(Trap::OutOfBoundsTable))?
                    .clone();
                drop(tables);
                let mut tab = tab.borrow_mut();
                if i >= tab.elems.len() {
                    return Err(Error::Trap(Trap::OutOfBoundsTable));
                }
                tab.elems[i] = table_elem(v, &inst);
            }
            Instr::TableInit { elem, table } => {
                let inst = self.cur_inst();
                let n = self.pop_i32() as u32 as usize;
                let src = self.pop_i32() as u32 as usize;
                let dst = self.pop_i32() as u32 as usize;
                let vals: Vec<TableElem> = {
                    let elems = inst.elems.borrow();
                    let seg = elems
                        .get(elem as usize)
                        .ok_or(Error::Trap(Trap::OutOfBoundsTable))?;
                    if src + n > seg.len() {
                        return Err(Error::Trap(Trap::OutOfBoundsTable));
                    }
                    seg[src..src + n].to_vec()
                };
                let tables = inst.tables.borrow();
                let tab = tables
                    .get(table as usize)
                    .ok_or(Error::Trap(Trap::OutOfBoundsTable))?
                    .clone();
                drop(tables);
                let mut tab = tab.borrow_mut();
                if dst + n > tab.elems.len() {
                    return Err(Error::Trap(Trap::OutOfBoundsTable));
                }
                tab.elems[dst..dst + n].clone_from_slice(&vals);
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
                let tables = inst.tables.borrow();
                let get = |idx: u32| -> Result<Rc<RefCell<Table>>, Error> {
                    tables
                        .get(idx as usize)
                        .cloned()
                        .ok_or(Error::Trap(Trap::OutOfBoundsTable))
                };
                if dst == src {
                    let tab = get(dst)?;
                    let mut tab = tab.borrow_mut();
                    if d + n > tab.elems.len() || s + n > tab.elems.len() {
                        return Err(Error::Trap(Trap::OutOfBoundsTable));
                    }
                    // overlap-safe via temp (TableElem is not Copy)
                    let tmp = tab.elems[s..s + n].to_vec();
                    tab.elems[d..d + n].clone_from_slice(&tmp);
                } else {
                    let vals: Vec<TableElem> = {
                        let stab = get(src)?;
                        let stab = stab.borrow();
                        if s + n > stab.elems.len() {
                            return Err(Error::Trap(Trap::OutOfBoundsTable));
                        }
                        stab.elems[s..s + n].to_vec()
                    };
                    let dtab = get(dst)?;
                    let mut dtab = dtab.borrow_mut();
                    if d + n > dtab.elems.len() {
                        return Err(Error::Trap(Trap::OutOfBoundsTable));
                    }
                    dtab.elems[d..d + n].clone_from_slice(&vals);
                }
            }
            Instr::TableGrow(t) => {
                let inst = self.cur_inst();
                let n = self.pop_i32() as u32;
                let v = self.stack.pop().unwrap();
                let tables = inst.tables.borrow();
                let tab = tables
                    .get(t as usize)
                    .ok_or(Error::Trap(Trap::OutOfBoundsTable))?
                    .clone();
                drop(tables);
                let mut tab = tab.borrow_mut();
                let old = tab.elems.len() as u64;
                let new = old + n as u64;
                let room = new as usize - tab.elems.len();
                let growable = new <= MAX_TABLE_ENTRIES
                    && !tab.max.is_some_and(|m| new > m)
                    && tab.elems.try_reserve(room).is_ok();
                if !growable {
                    self.push_i32(-1);
                } else {
                    let e = table_elem(v, &inst);
                    tab.elems.resize(new as usize, e);
                    self.push_i32(old as i32);
                }
            }
            Instr::TableSize(t) => {
                let inst = self.cur_inst();
                let tables = inst.tables.borrow();
                let tab = tables
                    .get(t as usize)
                    .ok_or(Error::Trap(Trap::OutOfBoundsTable))?;
                self.push_i32(tab.borrow().elems.len() as i32);
            }
            Instr::TableFill(t) => {
                let inst = self.cur_inst();
                let n = self.pop_i32() as u32 as usize;
                let v = self.stack.pop().unwrap();
                let d = self.pop_i32() as u32 as usize;
                let tables = inst.tables.borrow();
                let tab = tables
                    .get(t as usize)
                    .ok_or(Error::Trap(Trap::OutOfBoundsTable))?
                    .clone();
                drop(tables);
                let mut tab = tab.borrow_mut();
                if d + n > tab.elems.len() {
                    return Err(Error::Trap(Trap::OutOfBoundsTable));
                }
                let e = table_elem(v, &inst);
                for slot in &mut tab.elems[d..d + n] {
                    *slot = e.clone();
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
                    let mrc = mem0(inst)?;
                    let mem = mrc.borrow();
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
                let mrc = mem0(inst)?;
                let mut mem = mrc.borrow_mut();
                if end > mem.data.len() as u64 {
                    return Err(Error::Trap(Trap::OutOfBoundsMemory));
                }
                mem.data[ea as usize..end as usize].copy_from_slice(&bytes[..size as usize]);
            }
            Instr::MemorySize => {
                let inst = self.cur_inst();
                let mrc = mem0(&inst)?;
                self.push_i32(mrc.borrow().size_pages() as i32);
            }
            Instr::MemoryGrow => {
                let inst = self.cur_inst();
                let delta = self.pop_i32() as u32;
                // grow updates the shared MemView in place, so every
                // instance aliasing this memory sees the new buffer
                let mrc = mem0(&inst)?;
                let old = mrc.borrow_mut().grow(delta);
                self.push_i32(old);
            }
            Instr::MemoryInit { data } => {
                let inst = self.cur_inst();
                let n = self.pop_i32() as u32 as usize;
                let src = self.pop_i32() as u32 as usize;
                let dst = self.pop_i32() as u32 as usize;
                let bytes: Vec<u8> = {
                    let datas = inst.datas.borrow();
                    let seg = datas
                        .get(data as usize)
                        .ok_or(Error::Trap(Trap::OutOfBoundsMemory))?;
                    if src + n > seg.len() {
                        return Err(Error::Trap(Trap::OutOfBoundsMemory));
                    }
                    seg[src..src + n].to_vec()
                };
                let mrc = mem0(&inst)?;
                let mut mem = mrc.borrow_mut();
                if dst + n > mem.data.len() {
                    return Err(Error::Trap(Trap::OutOfBoundsMemory));
                }
                mem.data[dst..dst + n].copy_from_slice(&bytes);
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
                let mrc = mem0(&inst)?;
                let mut mem = mrc.borrow_mut();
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
                let mrc = mem0(&inst)?;
                let mut mem = mrc.borrow_mut();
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
                let a = self.pop_f32() as f64;
                self.push_i32(trunc_to_int(a, true, false)? as i32);
            }
            I32TruncF32U => {
                let a = self.pop_f32() as f64;
                self.push_i32(trunc_to_int(a, false, false)? as i32);
            }
            I32TruncF64S => {
                let a = self.pop_f64();
                self.push_i32(trunc_to_int(a, true, false)? as i32);
            }
            I32TruncF64U => {
                let a = self.pop_f64();
                self.push_i32(trunc_to_int(a, false, false)? as i32);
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
                let a = self.pop_f32() as f64;
                self.push_i64(trunc_to_int(a, true, true)?);
            }
            I64TruncF32U => {
                let a = self.pop_f32() as f64;
                self.push_i64(trunc_to_int(a, false, true)?);
            }
            I64TruncF64S => {
                let a = self.pop_f64();
                self.push_i64(trunc_to_int(a, true, true)?);
            }
            I64TruncF64U => {
                let a = self.pop_f64();
                self.push_i64(trunc_to_int(a, false, true)?);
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
                let a = self.pop_f32() as f64;
                self.push_i32(trunc_sat_to_int(a, true, false) as i32);
            }
            I32TruncSatF32U => {
                let a = self.pop_f32() as f64;
                self.push_i32(trunc_sat_to_int(a, false, false) as i32);
            }
            I32TruncSatF64S => {
                let a = self.pop_f64();
                self.push_i32(trunc_sat_to_int(a, true, false) as i32);
            }
            I32TruncSatF64U => {
                let a = self.pop_f64();
                self.push_i32(trunc_sat_to_int(a, false, false) as i32);
            }
            I64TruncSatF32S => {
                let a = self.pop_f32() as f64;
                self.push_i64(trunc_sat_to_int(a, true, true));
            }
            I64TruncSatF32U => {
                let a = self.pop_f32() as f64;
                self.push_i64(trunc_sat_to_int(a, false, true));
            }
            I64TruncSatF64S => {
                let a = self.pop_f64();
                self.push_i64(trunc_sat_to_int(a, true, true));
            }
            I64TruncSatF64U => {
                let a = self.pop_f64();
                self.push_i64(trunc_sat_to_int(a, false, true));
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
        assert_eq!(core::mem::size_of::<Val>(), 16);
        assert_eq!(layout::VAL_PAYLOAD_OFF, 8);
        // JIT code only relies on `val` being the first field of Global
        assert_eq!(layout::GLOBAL_VAL, 0);
        assert_eq!(layout::GLOBAL_PTR_SIZE, 8);
    }
}

#[cfg(test)]
mod link_tests {
    use super::*;

    /// A module importing one `() -> ()` function as `x.f`.
    const MINIMAL_IMPORT_MODULE: [u8; 23] = [
        0x00, 0x61, 0x73, 0x6D, 0x01, 0x00, 0x00, 0x00, // magic + version
        0x01, 0x04, 0x01, 0x60, 0x00, 0x00, // type: [] -> []
        0x02, 0x07, 0x01, 0x01, 0x78, 0x01, 0x66, 0x00, 0x00, // import x.f
    ];

    /// An instance whose only function is the (unresolved) `x.f` import.
    fn instance(store: &Store) -> Rc<Instance> {
        let module = Rc::new(crate::binary::decode(&MINIMAL_IMPORT_MODULE).unwrap());
        store.instantiate(module).unwrap()
    }

    /// Test-only: turn `inst`'s func 0 into a link to `target`'s func 0. A
    /// cycle cannot be built through the API, since funcs are fixed once the
    /// instance is Rc'd, and nothing else borrows the vec here.
    fn link_to(inst: &Rc<Instance>, target: &Rc<Instance>) {
        unsafe {
            let funcs = core::ptr::addr_of_mut!((*(Rc::as_ptr(inst) as *mut Instance)).funcs);
            (&mut *funcs)[0] = FuncInst::Host {
                typeidx: 0,
                host: HostFunc::Link {
                    inst: target.clone(),
                    func: 0,
                },
            };
        }
    }

    #[test]
    fn resolve_follows_a_link_to_the_target_function() {
        let store = Store::new();
        let src = instance(&store);
        let dst = instance(&store);
        link_to(&src, &dst);
        let vm = Vm::new();
        assert!(matches!(
            vm.resolve(src, 0),
            Ok(CallTarget::Host(HostFunc::Nop, 0, _))
        ));
    }

    #[test]
    fn resolve_rejects_a_cyclic_import_link() {
        let store = Store::new();
        let a = instance(&store);
        let b = instance(&store);
        link_to(&a, &b);
        link_to(&b, &a);
        let vm = Vm::new();
        match vm.resolve(a, 0) {
            Err(Error::Host(_)) => {}
            Err(e) => panic!("expected Error::Host, got {e:?}"),
            Ok(_) => panic!("a cyclic import link must not resolve"),
        }
    }
}
