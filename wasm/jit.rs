//! The JIT: fused basic-block machine code driven by a pool-based runner
//! loop. The arch backend compiles each wasm basic block to one machine-code
//! block with C ABI `extern "C" fn(vm: *mut Vm)`; the runner calls the block
//! for the current frame's pc and loops — wasm calls only push frames (never
//! native recursion, so nothing >2 KiB ever lands on a kernel stack). The
//! block leaves the next pc in `frame.pc`. Hot ops (int/FP ALU, locals,
//! globals, memory) are native with a register window over the operand
//! stack; cold paths (traps, calls, table/bulk ops, not-yet-native ops)
//! go through the `extern "C"` helpers in this module.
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
        // the current block leaves the next pc in frame.pc
        let (pc, jit) = {
            let f = vm.frames_mut().last_mut().ok_or(Error::Host("jit: no frame".into()))?;
            let pc = f.pc;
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
// extern "C" helpers called from generated code (cold paths only: control
// flow that mutates the runtime ctrl stack, calls, traps, and ops not yet
// lowered natively — the block flushes its register window to the stack
// before calling these)
// ============================================================================

/// Push a block label and fall through to pc+1. # Safety: JIT code.
#[no_mangle]
pub extern "C" fn jh_block(vm: *mut Vm, pc: u32, arity: u32, end: u32, params: u32) {
    let vm = unsafe { &mut *vm };
    let height = vm.stack_mut().len() - params as usize;
    let f = vm.frames_mut().last_mut().unwrap();
    f.ctrl.push(crate::interp::Ctrl {
        height,
        arity,
        end_pc: end as usize,
        start_pc: 0,
        is_loop: false,
    });
    f.pc = pc as usize + 1;
}

/// Push a loop label (branch target = pc+1) and fall through. # Safety: JIT.
#[no_mangle]
pub extern "C" fn jh_loop(vm: *mut Vm, pc: u32, arity: u32) {
    let vm = unsafe { &mut *vm };
    let height = vm.stack_mut().len() - arity as usize; // label height excl params
    let f = vm.frames_mut().last_mut().unwrap();
    f.ctrl.push(crate::interp::Ctrl {
        height,
        arity,
        end_pc: 0,
        start_pc: pc as usize + 1,
        is_loop: true,
    });
    f.pc = pc as usize + 1;
}

/// If: pop cond, push label, jump to pc+1 or else_pc. # Safety: JIT code.
#[no_mangle]
pub extern "C" fn jh_if(vm: *mut Vm, pc: u32, arity: u32, else_pc: u32, end: u32, params: u32) {
    let vm = unsafe { &mut *vm };
    let cond = match vm.stack_mut().pop() {
        Some(Val::I32(v)) => v,
        _ => unreachable!("validated"),
    };
    let height = vm.stack_mut().len() - params as usize;
    let f = vm.frames_mut().last_mut().unwrap();
    f.ctrl.push(crate::interp::Ctrl {
        height,
        arity,
        end_pc: end as usize,
        start_pc: 0,
        is_loop: false,
    });
    f.pc = if cond != 0 { pc as usize + 1 } else { else_pc as usize };
}

/// End: pop the label (keep the func-level one), fall through. # Safety: JIT.
#[no_mangle]
pub extern "C" fn jh_end(vm: *mut Vm, pc: u32) {
    let vm = unsafe { &mut *vm };
    let f = vm.frames_mut().last_mut().unwrap();
    if f.ctrl.len() > 1 {
        f.ctrl.pop();
    }
    f.pc = pc as usize + 1;
}

/// Jmp: unconditional jump. # Safety: JIT code.
#[no_mangle]
pub extern "C" fn jh_jmp(vm: *mut Vm, target: u32) {
    unsafe { &mut *vm }.frames_mut().last_mut().unwrap().pc = target as usize;
}

/// Branch: returns nothing; sets frame.pc. # Safety: JIT-generated code.
#[no_mangle]
pub extern "C" fn jh_branch(vm: *mut Vm, depth: u32) {
    unsafe { &mut *vm }.branch_pub(depth);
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

/// Call: set the caller's pc to pc+1, then push the callee frame. Returns 0
/// on success, or a trap ordinal+1 to unwind with. # Safety: JIT code.
#[no_mangle]
pub extern "C" fn jh_call(vm: *mut Vm, pc: u32, func: u32) -> u64 {
    let vm = unsafe { &mut *vm };
    let inst = vm.frames_mut().last().unwrap().inst.clone();
    vm.frames_mut().last_mut().unwrap().pc = pc as usize + 1;
    match vm.call_pub(inst, func) {
        Ok(()) => 0,
        Err(Error::Trap(t)) => trap_ordinal(t) as u64 + 1,
        Err(_) => 1,
    }
}

/// call_indirect: set caller pc, pop the table index, type-check, call.
/// Returns trap ordinal+1 on failure. # Safety: JIT-generated code.
#[no_mangle]
pub extern "C" fn jh_call_indirect(vm: *mut Vm, pc: u32, typeidx: u32, table: u32) -> u64 {
    let vm = unsafe { &mut *vm };
    let inst = vm.frames_mut().last().unwrap().inst.clone();
    vm.frames_mut().last_mut().unwrap().pc = pc as usize + 1;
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

/// Grow the value stack (cold path: a JIT push found len == cap).
/// # Safety: JIT-generated code.
#[no_mangle]
pub extern "C" fn jh_stack_grow(vm: *mut Vm) {
    unsafe { &mut *vm }.grow_stack_pub();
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

/// Run one instruction through the interpreter's match (used by JIT blocks
/// for ops not lowered natively). Returns trap ordinal+1 on trap.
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

pub(crate) fn trap_ordinal(t: Trap) -> u8 {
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
