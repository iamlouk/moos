-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/WithDesugarA.dhall | FileCheck %s

-- CHECK: {{\\x : [{] a : [{] b : [{] c : [{][}] [}] [}] [}] -> x with a\.b\.c = 42}}
