-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IntegerClampNegativeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{0}}
