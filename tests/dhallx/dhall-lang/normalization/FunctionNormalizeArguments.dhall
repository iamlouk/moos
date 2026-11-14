-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/FunctionNormalizeArgumentsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Bool -> x}}
