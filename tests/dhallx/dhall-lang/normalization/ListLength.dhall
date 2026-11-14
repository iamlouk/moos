-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListLengthA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{List/length}}
