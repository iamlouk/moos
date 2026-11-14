-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IfTrivialA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Bool -> x}}
