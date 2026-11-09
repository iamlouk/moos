//! JIT backends behind a [`JITBackend`] trait + name-keyed registry; the
//! interpreter (interp.rs) stays forever as fallback/reference. Emission logic
//! (operand tracking, bounds checks, branch fixups, trap stubs) is shared
//! here; only the instruction encoders are per-arch (arch/arm64.rs,
//! arch/rv64.rs). W^X exec pages at kernel integration (emit RW, remap RX).
