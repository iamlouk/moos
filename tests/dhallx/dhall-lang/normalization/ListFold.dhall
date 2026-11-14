-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListFoldA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{List/fold}}
