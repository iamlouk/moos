-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/WithDesugarA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : [{] a : [{] b : [{] c : [{][}] [}] [}] [}] -> x with a\.b\.c = 42}}
