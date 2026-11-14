-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/FunctionApplicationNormalizeArgumentsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\f : \(Bool -> Natural\) -> \\x : Bool -> f x}}
