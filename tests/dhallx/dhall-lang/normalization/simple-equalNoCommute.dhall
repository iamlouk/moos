-- RUN: %dhall --normalize %lang/tests/normalization/success/simple/equalNoCommuteA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Bool -> !x}}
