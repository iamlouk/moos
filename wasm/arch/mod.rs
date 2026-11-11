//! Per-arch JIT emitters (named encodings, no raw opcode literals outside
//! these files). Exactly one is selected at build.

#[cfg(target_arch = "aarch64")]
pub mod arm64;
// also compiled into host unit tests (cfg(test)) for encoding checks
#[cfg(any(target_arch = "riscv64", test))]
pub mod rv64;
