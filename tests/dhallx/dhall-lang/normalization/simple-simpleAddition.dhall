-- RUN: %dhall --normalize %lang/tests/normalization/success/simple/simpleAdditionA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{1}}
