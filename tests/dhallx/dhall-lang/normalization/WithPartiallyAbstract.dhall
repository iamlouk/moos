-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/WithPartiallyAbstractA.dhall | FileCheck %s

-- CHECK: {{\\x : [{] b : [{] c : [{][}] [}] [}] -> [{] a = x with b\.c = 42 [}]}}
