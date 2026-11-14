-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/SomeNormalizeArgumentsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Bool -> \\y : Bool -> Some x}}
