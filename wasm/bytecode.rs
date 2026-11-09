//! Compilation of validated function bodies to a flat `Vec<Instr>` — one big
//! enum with grouped payload structs for instruction families. Execution
//! (interp.rs) and the JIT (jit.rs) both lower from this bytecode.
