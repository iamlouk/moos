-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListLastTwoA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Some 2}}
