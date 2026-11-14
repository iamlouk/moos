-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListHeadTwoA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Some 1}}
