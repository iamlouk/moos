-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/FunctionNormalizeArgumentsA.dhall | FileCheck %s

-- CHECK: {{\\x : Bool -> x}}
