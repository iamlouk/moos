-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListReverseTwoA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\[2, 1\]}}
