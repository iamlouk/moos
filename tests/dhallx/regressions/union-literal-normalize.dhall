-- RUN: %dhall --normalize < %s | FileCheck %s
-- CHECK: <Riscv>.Riscv 1
< Riscv = 1 >
