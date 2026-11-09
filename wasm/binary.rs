//! Binary decoder: wasm module bytes → [`Module`] (validated in validate.rs).
//!
//! No raw hex opcode literals: every opcode/section/kind is a named enum
//! variant (same rule as the C engine's WOP_* names).
