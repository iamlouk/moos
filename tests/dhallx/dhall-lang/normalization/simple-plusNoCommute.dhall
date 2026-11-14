-- RUN: %dhall --normalize %lang/tests/normalization/success/simple/plusNoCommuteA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Natural -> x \+ 1}}
