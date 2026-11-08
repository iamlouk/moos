-- RUN: %dhall --json < %s | FileCheck %s
-- CHECK: {"Riscv":{"x":1}}
< Riscv = { x = 1 } >
