//! The JIT: per-instruction machine-code blocks driven by a pool-based
//! runner loop. Each `Instr` at `pc` compiles to one small block with C ABI
//! `extern "C" fn(vm: *mut Vm)`; the runner calls the block for the current
//! frame's pc and loops — wasm calls only push frames (never native
//! recursion, so nothing >2 KiB ever lands on a kernel stack). Stateful ops
//! (memory/table/global/call/host/FP-NaN) go through `extern "C"` helpers in
//! this module; pure arithmetic is inlined by the arch backend.
//!
//! The arch backend (arch/arm64.rs, arch/rv64.rs) is selected at build time
//! behind the [`JITBackend`] trait; the interpreter stays as fallback.

use alloc::rc::Rc;
use alloc::vec::Vec;

use crate::binary::{Module, ValType};
use crate::bytecode::{Func, Instr};
use crate::interp::{Instance, Store, Trap, Val, Vm};
use crate::Error;

// ============================================================================
// Backend trait + registry
// ============================================================================

/// One compiled function: machine code with one entry block per pc.
pub trait CompiledFunc {
    /// Entry block for the instruction at `pc` (C ABI `fn(*mut Vm)`).
    fn entry(&self, pc: usize) -> *const u8;
    fn len_pcs(&self) -> usize;
}

/// Arch backend: lowers one function's bytecode to machine code.
pub trait JITBackend {
    fn compile_func(&mut self, m: &Module, f: &Func) -> Result<Box<dyn CompiledFunc>, Error>;
}

/// The build-selected backend (arm64 native here; rv64 added in R4).
pub fn backend() -> Result<Box<dyn JITBackend>, Error> {
    #[cfg(target_arch = "aarch64")]
    {
        Ok(Box::new(crate::arch::arm64::Arm64JIT::new()?))
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        Err(Error::Host("no JIT backend for this arch".into()))
    }
}

// ============================================================================
// Runner
// ============================================================================

/// Run `inst.funcs[func]` under the JIT: same frame protocol as the
/// interpreter, but each instruction executes as a machine-code block.
pub fn run(_store: &Store, inst: &Rc<Instance>, func: u32, args: &[Val]) -> Result<Vec<Val>, Error> {
    let mut vm = Vm::new();
    vm.stack_mut().extend_from_slice(args);
    vm.push_call(inst.clone(), func)?;
    loop {
        // current frame's next block
        let (pc, jit) = {
            let f = vm.frames_mut().last_mut().ok_or(Error::Host("jit: no frame".into()))?;
            f.pc += 1;
            let pc = f.pc - 1;
            let jit = match &f.inst.funcs[f.funcidx as usize] {
                crate::interp::FuncInst::Wasm { jit: Some(j), .. } => j.clone(),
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
        if vm.frames_mut().is_empty() {
            break;
        }
    }
    Ok(vm.stack_mut().take())
}

// ============================================================================
// extern "C" helpers called from generated code
// ============================================================================

/// A Val marshaled across the C ABI (machine code moves it as x0/x1).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct RawVal {
    pub tag: u64,
    pub payload: u64,
}

impl RawVal {
    pub fn from_val(v: Val) -> RawVal {
        match v {
            Val::I32(x) => RawVal { tag: 0, payload: x as u32 as u64 },
            Val::I64(x) => RawVal { tag: 1, payload: x as u64 },
            Val::F32(b) => RawVal { tag: 2, payload: b as u64 },
            Val::F64(b) => RawVal { tag: 3, payload: b },
            Val::FuncRef(f) => RawVal { tag: 4, payload: f.map(|x| x as u64).unwrap_or(u64::MAX) },
            Val::ExternRef(h) => RawVal { tag: 5, payload: h },
        }
    }

    pub fn to_val(self) -> Val {
        match self.tag {
            0 => Val::I32(self.payload as u32 as i32),
            1 => Val::I64(self.payload as i64),
            2 => Val::F32(self.payload as u32),
            3 => Val::F64(self.payload),
            4 => Val::FuncRef(if self.payload == u64::MAX { None } else { Some(self.payload as u32) }),
            _ => Val::ExternRef(self.payload),
        }
    }
}

/// # Safety
/// Called from JIT-generated code with the live Vm pointer.
#[no_mangle]
pub extern "C" fn jh_pop(vm: *mut Vm) -> RawVal {
    let v = unsafe { &mut *vm }.stack_mut().pop().unwrap();
    RawVal::from_val(v)
}

/// # Safety
/// Called from JIT-generated code with the live Vm pointer.
#[no_mangle]
pub extern "C" fn jh_push(vm: *mut Vm, v: RawVal) {
    unsafe { &mut *vm }.stack_mut().push(v.to_val());
}

/// # Safety
/// Called from JIT-generated code with the live Vm pointer.
#[no_mangle]
pub extern "C" fn jh_pop_i32(vm: *mut Vm) -> i32 {
    match unsafe { &mut *vm }.stack_mut().pop() {
        Some(Val::I32(v)) => v,
        _ => unreachable!("validated"),
    }
}

/// # Safety
/// Called from JIT-generated code with the live Vm pointer.
#[no_mangle]
pub extern "C" fn jh_push_i32(vm: *mut Vm, v: i32) {
    unsafe { &mut *vm }.stack_mut().push(Val::I32(v));
}

/// # Safety
/// Called from JIT-generated code with the live Vm pointer.
#[no_mangle]
pub extern "C" fn jh_pop_i64(vm: *mut Vm) -> i64 {
    match unsafe { &mut *vm }.stack_mut().pop() {
        Some(Val::I64(v)) => v,
        _ => unreachable!("validated"),
    }
}

/// # Safety
/// Called from JIT-generated code with the live Vm pointer.
#[no_mangle]
pub extern "C" fn jh_push_i64(vm: *mut Vm, v: i64) {
    unsafe { &mut *vm }.stack_mut().push(Val::I64(v));
}

/// # Safety
/// Called from JIT-generated code with the live Vm pointer.
#[no_mangle]
pub extern "C" fn jh_pop_f64(vm: *mut Vm) -> u64 {
    match unsafe { &mut *vm }.stack_mut().pop() {
        Some(Val::F64(b)) => b,
        _ => unreachable!("validated"),
    }
}

/// # Safety
/// Called from JIT-generated code with the live Vm pointer.
#[no_mangle]
pub extern "C" fn jh_push_f64(vm: *mut Vm, b: u64) {
    unsafe { &mut *vm }.stack_mut().push(Val::F64(b));
}

/// # Safety
/// Called from JIT-generated code with the live Vm pointer.
#[no_mangle]
pub extern "C" fn jh_pop_f32(vm: *mut Vm) -> u32 {
    match unsafe { &mut *vm }.stack_mut().pop() {
        Some(Val::F32(b)) => b,
        _ => unreachable!("validated"),
    }
}

/// # Safety
/// Called from JIT-generated code with the live Vm pointer.
#[no_mangle]
pub extern "C" fn jh_push_f32(vm: *mut Vm, b: u32) {
    unsafe { &mut *vm }.stack_mut().push(Val::F32(b));
}

/// Local get: returns the raw slot value. `i` is the local index.
/// # Safety
/// Called from JIT-generated code.
#[no_mangle]
pub extern "C" fn jh_local_get(vm: *mut Vm, i: u32) -> RawVal {
    let vm = unsafe { &mut *vm };
    let base = vm.frames_mut().last().unwrap().base;
    RawVal::from_val(vm.stack_mut()[base + i as usize])
}

/// # Safety
/// Called from JIT-generated code.
#[no_mangle]
pub extern "C" fn jh_local_set(vm: *mut Vm, i: u32, v: RawVal) {
    let vm = unsafe { &mut *vm };
    let base = vm.frames_mut().last().unwrap().base;
    let v = v.to_val();
    vm.stack_mut()[base + i as usize] = v;
}

/// # Safety
/// Called from JIT-generated code.
#[no_mangle]
pub extern "C" fn jh_local_tee(vm: *mut Vm, i: u32, v: RawVal) -> RawVal {
    let vm = unsafe { &mut *vm };
    let base = vm.frames_mut().last().unwrap().base;
    vm.stack_mut()[base + i as usize] = v.to_val();
    v
}

/// # Safety
/// Called from JIT-generated code.
#[no_mangle]
pub extern "C" fn jh_global_get(vm: *mut Vm, i: u32) -> RawVal {
    let vm = unsafe { &mut *vm };
    let g = vm.frames_mut().last().unwrap().inst.globals.borrow()[i as usize].val;
    RawVal::from_val(g)
}

/// # Safety
/// Called from JIT-generated code.
#[no_mangle]
pub extern "C" fn jh_global_set(vm: *mut Vm, i: u32, v: RawVal) {
    let vm = unsafe { &mut *vm };
    let inst = vm.frames_mut().last().unwrap().inst.clone();
    inst.globals.borrow_mut()[i as usize].val = v.to_val();
}

/// Branch: returns 0. # Safety: JIT-generated code.
#[no_mangle]
pub extern "C" fn jh_branch(vm: *mut Vm, depth: u32) {
    unsafe { &mut *vm }.branch_pub(depth);
}

/// Call: returns 0 on success, or a trap ordinal to unwind with.
/// # Safety: JIT-generated code.
#[no_mangle]
pub extern "C" fn jh_call(vm: *mut Vm, func: u32) -> u64 {
    let vm = unsafe { &mut *vm };
    let inst = vm.frames_mut().last().unwrap().inst.clone();
    match vm.call_pub(inst, func) {
        Ok(()) => 0,
        Err(Error::Trap(t)) => trap_ordinal(t) as u64 + 1,
        Err(e) => {
            vm.set_trap(Trap::Unreachable); // host errors surface as errors below
            let _ = e;
            1
        }
    }
}

/// Record a trap for the runner to unwind with. # Safety: JIT-generated code.
#[no_mangle]
pub extern "C" fn jh_trap(vm: *mut Vm, ordinal: u64) {
    if ordinal > 0 {
        unsafe { &mut *vm }.set_trap(trap_from_ordinal((ordinal - 1) as u8));
    }
}

/// Return from the current frame. # Safety: JIT-generated code.
#[no_mangle]
pub extern "C" fn jh_ret(vm: *mut Vm) {
    unsafe { &mut *vm }.ret_pub();
}

/// Unreachable. # Safety: JIT-generated code.
#[no_mangle]
pub extern "C" fn jh_unreachable(vm: *mut Vm) {
    unsafe { &mut *vm }.set_trap(Trap::Unreachable);
}

/// Load from memory: ea = zero-extended i32 addr + offset. Returns the raw
/// value payload; sets a trap and returns 0 on OOB (caller checks via
/// jh_trap after). Simpler: returns trap ordinal+1 on failure, 0 + pushes value.
/// We use: returns (ordinal+1) on trap, else pushes the value and returns 0.
/// # Safety: JIT-generated code.
#[no_mangle]
pub extern "C" fn jh_load(
    vm: *mut Vm,
    addr: u32,
    offset: u64,
    size: u8,
    signed: bool,
    ty: u8,
) -> u64 {
    let vm = unsafe { &mut *vm };
    let inst = vm.frames_mut().last().unwrap().inst.clone();
    let ea = addr as u64 + offset;
    let end = ea + size as u64;
    let mems = inst.mems.borrow();
    let Some(mem) = mems.first() else {
        vm.set_trap(Trap::OutOfBoundsMemory);
        return 1;
    };
    if end > mem.data.len() as u64 {
        vm.set_trap(Trap::OutOfBoundsMemory);
        return 1;
    }
    let b = &mem.data[ea as usize..end as usize];
    let v = match ty {
        0 => {
            let mut a = [0u8; 4];
            a[..size as usize].copy_from_slice(b);
            let raw = u32::from_le_bytes(a);
            if signed && size < 4 {
                let shift = 32 - size as u32 * 8;
                Val::I32(((raw << shift) as i32 >> shift) as i32)
            } else {
                Val::I32(raw as i32)
            }
        }
        1 => {
            let mut a = [0u8; 8];
            a[..size as usize].copy_from_slice(b);
            let raw = u64::from_le_bytes(a);
            if signed && size < 8 {
                let shift = 64 - size as u32 * 8;
                Val::I64(((raw << shift) as i64 >> shift) as i64)
            } else {
                Val::I64(raw as i64)
            }
        }
        2 => {
            let mut a = [0u8; 4];
            a.copy_from_slice(b);
            Val::F32(u32::from_le_bytes(a))
        }
        _ => {
            let mut a = [0u8; 8];
            a.copy_from_slice(b);
            Val::F64(u64::from_le_bytes(a))
        }
    };
    vm.stack_mut().push(v);
    0
}

/// Store to memory. Returns trap ordinal+1 on OOB, else 0.
/// # Safety: JIT-generated code.
#[no_mangle]
pub extern "C" fn jh_store(
    vm: *mut Vm,
    v: RawVal,
    addr: u32,
    offset: u64,
    size: u8,
) -> u64 {
    let vm = unsafe { &mut *vm };
    let inst = vm.frames_mut().last().unwrap().inst.clone();
    let ea = addr as u64 + offset;
    let end = ea + size as u64;
    let bytes: Vec<u8> = match v.to_val() {
        Val::I32(x) => (x as u32).to_le_bytes()[..size as usize].to_vec(),
        Val::I64(x) => (x as u64).to_le_bytes()[..size as usize].to_vec(),
        Val::F32(b) => b.to_le_bytes()[..size as usize].to_vec(),
        Val::F64(b) => b.to_le_bytes()[..size as usize].to_vec(),
        _ => unreachable!("validated"),
    };
    let mut mems = inst.mems.borrow_mut();
    let Some(mem) = mems.first_mut() else {
        vm.set_trap(Trap::OutOfBoundsMemory);
        return 1;
    };
    if end > mem.data.len() as u64 {
        vm.set_trap(Trap::OutOfBoundsMemory);
        return 1;
    }
    mem.data[ea as usize..end as usize].copy_from_slice(&bytes);
    0
}

/// call_indirect: returns trap ordinal+1 on failure, else pushes nothing
/// (the call frame is pushed by jh_call_indirect internally).
/// # Safety: JIT-generated code.
#[no_mangle]
pub extern "C" fn jh_call_indirect(
    vm: *mut Vm,
    typeidx: u32,
    table: u32,
) -> u64 {
    let vm = unsafe { &mut *vm };
    let inst = vm.frames_mut().last().unwrap().inst.clone();
    let r = (|| -> Result<(), Trap> {
        let i = match vm.stack_mut().pop() {
            Some(Val::I32(v)) => v as u32 as usize,
            _ => unreachable!(),
        };
        let func = {
            let tables = inst.tables.borrow();
            let tab = tables.get(table as usize).ok_or(Trap::OutOfBoundsTable)?;
            match tab.elems.get(i) {
                None => return Err(Trap::UndefinedElement),
                Some(Val::FuncRef(Some(f))) => *f,
                Some(_) => return Err(Trap::UninitializedElement),
            }
        };
        let want = &inst.module.types[typeidx as usize];
        let got = match &inst.funcs[func as usize] {
            crate::interp::FuncInst::Wasm { typeidx, .. }
            | crate::interp::FuncInst::Host { typeidx, .. } => {
                &inst.module.types[*typeidx as usize]
            }
        };
        if want != got {
            return Err(Trap::IndirectCallTypeMismatch);
        }
        vm.call_pub(inst, func).map_err(|e| match e {
            Error::Trap(t) => t,
            _ => Trap::Unreachable,
        })
    })();
    match r {
        Ok(()) => 0,
        Err(t) => trap_ordinal(t) as u64 + 1,
    }
}

// table/memory bulk ops, memory size/grow — all trap-ordinal+1 style
/// # Safety: JIT-generated code.
#[no_mangle]
pub extern "C" fn jh_memory_size(vm: *mut Vm) {
    let vm = unsafe { &mut *vm };
    let inst = vm.frames_mut().last().unwrap().inst.clone();
    let mems = inst.mems.borrow();
    let pages = mems.first().map(|m| m.size_pages()).unwrap_or(0);
    vm.stack_mut().push(Val::I32(pages as i32));
}

/// # Safety: JIT-generated code.
#[no_mangle]
pub extern "C" fn jh_memory_grow(vm: *mut Vm) -> u64 {
    let vm = unsafe { &mut *vm };
    let inst = vm.frames_mut().last().unwrap().inst.clone();
    let delta = match vm.stack_mut().pop() {
        Some(Val::I32(v)) => v as u32,
        _ => unreachable!(),
    };
    let mut mems = inst.mems.borrow_mut();
    let Some(mem) = mems.first_mut() else {
        vm.set_trap(Trap::OutOfBoundsMemory);
        return 1;
    };
    let old = mem.grow(delta);
    drop(mems);
    if let Some(m) = inst.mems.borrow().first() {
        inst.mem0_ptr.set(m.data.as_ptr() as *mut u8);
        inst.mem0_len.set(m.data.len());
    }
    vm.stack_mut().push(Val::I32(old));
    0
}

/// # Safety: JIT-generated code.
#[no_mangle]
pub extern "C" fn jh_table_get(vm: *mut Vm, t: u32) -> u64 {
    let vm = unsafe { &mut *vm };
    let inst = vm.frames_mut().last().unwrap().inst.clone();
    let i = match vm.stack_mut().pop() {
        Some(Val::I32(v)) => v as u32 as usize,
        _ => unreachable!(),
    };
    let tables = inst.tables.borrow();
    let Some(tab) = tables.get(t as usize) else {
        vm.set_trap(Trap::OutOfBoundsTable);
        return 1;
    };
    match tab.elems.get(i) {
        Some(v) => {
            vm.stack_mut().push(*v);
            0
        }
        None => {
            vm.set_trap(Trap::OutOfBoundsTable);
            1
        }
    }
}

/// # Safety: JIT-generated code.
#[no_mangle]
pub extern "C" fn jh_table_set(vm: *mut Vm, t: u32, v: RawVal) -> u64 {
    let vm = unsafe { &mut *vm };
    let inst = vm.frames_mut().last().unwrap().inst.clone();
    let i = match vm.stack_mut().pop() {
        Some(Val::I32(v)) => v as u32 as usize,
        _ => unreachable!(),
    };
    let mut tables = inst.tables.borrow_mut();
    let Some(tab) = tables.get_mut(t as usize) else {
        vm.set_trap(Trap::OutOfBoundsTable);
        return 1;
    };
    if i >= tab.elems.len() {
        vm.set_trap(Trap::OutOfBoundsTable);
        return 1;
    }
    tab.elems[i] = v.to_val();
    0
}

/// Generic numeric op dispatch (FP, conversions, div/rem traps): runs the
/// interpreter's exec_num. Returns trap ordinal+1 on trap, else 0.
/// # Safety: JIT-generated code.
#[no_mangle]
pub extern "C" fn jh_num(vm: *mut Vm, op: u32) -> u64 {
    let vm = unsafe { &mut *vm };
    let op = crate::bytecode::NumOp::from_ordinal(op);
    match vm.exec_num_pub(op) {
        Ok(()) => 0,
        Err(Error::Trap(t)) => trap_ordinal(t) as u64 + 1,
        Err(_) => 1,
    }
}

/// select: pops cond, b, a and pushes the chosen one. # Safety: JIT code.
#[no_mangle]
pub extern "C" fn jh_select(vm: *mut Vm) {
    let vm = unsafe { &mut *vm };
    let c = match vm.stack_mut().pop() {
        Some(Val::I32(v)) => v,
        _ => unreachable!(),
    };
    let b = vm.stack_mut().pop().unwrap();
    let a = vm.stack_mut().pop().unwrap();
    let v = if c != 0 { a } else { b };
    vm.stack_mut().push(v);
}

/// br_table: depths side-table (owned by the compiled func), default depth.
/// # Safety: JIT code.
#[no_mangle]
pub extern "C" fn jh_br_table(vm: *mut Vm, depths: *const u32, n: u32, default: u32) {
    let vm = unsafe { &mut *vm };
    let i = match vm.stack_mut().pop() {
        Some(Val::I32(v)) => v as u32 as usize,
        _ => unreachable!(),
    };
    let depth = if i < n as usize {
        unsafe { *depths.add(i) }
    } else {
        default
    };
    vm.branch_pub(depth);
}

/// Run one instruction through the interpreter's match (used by JIT blocks
/// for ops not yet lowered natively). Returns trap ordinal+1 on trap.
/// # Safety: JIT-generated code.
#[no_mangle]
pub extern "C" fn jh_exec_slow(vm: *mut Vm, pc: u32) -> u64 {
    let vm = unsafe { &mut *vm };
    let r = (|| -> Result<(), Error> {
        let f = vm.frames_mut().last().ok_or(Error::Host("no frame".into()))?;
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

// ----- trap ordinals ---------------------------------------------------------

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
];

fn trap_ordinal(t: Trap) -> u8 {
    TRAP_ORDINALS.iter().position(|x| *x == t).unwrap() as u8
}

fn trap_from_ordinal(o: u8) -> Trap {
    TRAP_ORDINALS[o as usize]
}

// ============================================================================
// Code buffer (host: mmap with MAP_JIT; kernel integration provides its own)
// ============================================================================

/// Allocate `size` bytes of executable memory and return the base.
/// Writes happen while RW; [`seal_exec`] flips to RX.
pub fn alloc_code(size: usize) -> Result<*mut u8, Error> {
    #[cfg(feature = "std")]
    {
        extern "C" {
            fn mmap(
                addr: *mut u8,
                len: usize,
                prot: i32,
                flags: i32,
                fd: i32,
                off: i64,
            ) -> *mut u8;
            fn pthread_jit_write_protect_np(enabled: i32);
        }
        const PROT_READ: i32 = 1;
        const PROT_WRITE: i32 = 2;
        const PROT_EXEC: i32 = 4;
        const MAP_PRIVATE: i32 = 0x02;
        const MAP_ANON: i32 = 0x1000; // macOS
        const MAP_JIT: i32 = 0x0800; // macOS
        unsafe {
            pthread_jit_write_protect_np(0);
            let p = mmap(
                core::ptr::null_mut(),
                size,
                PROT_READ | PROT_WRITE,
                MAP_PRIVATE | MAP_ANON | MAP_JIT,
                -1,
                0,
            );
            if p as isize == -1 {
                return Err(Error::Host("mmap failed".into()));
            }
            Ok(p)
        }
    }
    #[cfg(not(feature = "std"))]
    {
        let _ = size;
        Err(Error::Host("alloc_code needs the std host or a kernel embedder".into()))
    }
}

/// Flip a code buffer from RW to RX. Host: mprotect (after MAP_JIT write
/// protect re-enable). Kernel embedders do their W^X remap here instead.
pub fn seal_exec(base: *mut u8, size: usize) -> Result<(), Error> {
    #[cfg(feature = "std")]
    {
        extern "C" {
            fn mprotect(addr: *mut u8, len: usize, prot: i32) -> i32;
            fn pthread_jit_write_protect_np(enabled: i32);
        }
        const PROT_READ: i32 = 1;
        const PROT_EXEC: i32 = 4;
        unsafe {
            if std::env::var("NO_WP").is_ok() {
                // keep JIT write-protect disabled, just flip to RX
            } else {
                pthread_jit_write_protect_np(1);
            }
            if mprotect(base, size, PROT_READ | PROT_EXEC) != 0 {
                return Err(Error::Host("mprotect failed".into()));
            }
        }
        Ok(())
    }
    #[cfg(not(feature = "std"))]
    {
        let _ = (base, size);
        Ok(())
    }
}

// ============================================================================
// Store integration
// ============================================================================

/// Compile all defined functions of a module with the JIT (called from
/// Store::instantiate when the JIT backend is selected).
pub fn compile_module(store: &Store, inst: &mut Instance) -> Result<(), Error> {
    let mut be = backend()?;
    let module = inst.module.clone();
    let n_imp = module.import_counts().0 as usize;
    for (i, _) in module.funcs.iter().enumerate() {
        let f = crate::bytecode::compile_func(&module, n_imp as u32 + i as u32)?;
        let compiled = be.compile_func(&module, &f)?;
        if let crate::interp::FuncInst::Wasm { jit, .. } = &mut inst.funcs[n_imp + i] {
            *jit = Some(Rc::from(compiled));
        }
    }
    let _ = store;
    Ok(())
}

/// Re-export for cli.rs.
pub fn _unused(_: &Module, _: &Func, _: &[Instr], _: &[ValType]) {}
