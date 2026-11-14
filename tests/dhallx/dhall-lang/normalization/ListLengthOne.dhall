-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListLengthOneA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{1}}
