//! Per-arch JIT backends (named-enum encoding tables, no raw hex opcode
//! literals — same rule as the decoder). Exactly one is selected at build.

#[cfg(target_arch = "aarch64")]
pub mod arm64;
