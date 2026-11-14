-- RUN: %dhall --normalize %lang/tests/normalization/success/simple/timesNoCommuteA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Natural -> x \* 2}}
