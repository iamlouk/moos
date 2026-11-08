-- Union literals `< A = v >` typecheck with the inferred union type
-- RUN: %dhall --check < %s | FileCheck %s
-- CHECK: <Riscv : Natural>
< Riscv = 1 >
