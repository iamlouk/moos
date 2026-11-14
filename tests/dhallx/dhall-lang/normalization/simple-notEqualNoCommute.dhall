-- RUN: %dhall --normalize %lang/tests/normalization/success/simple/notEqualNoCommuteA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Bool -> !x}}
